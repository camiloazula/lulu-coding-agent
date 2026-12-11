//! Say an OTLP export failure once, not once per export.
//!
//! The batch span processor logs an `ERROR` for every export that fails, one
//! every few seconds for as long as the collector refuses (an `MLflow` on a
//! file store answers 403 to each), which buries every other line in the log.
//! [`ReportOnce`] wraps the exporter: the first failure, and a failure that
//! differs from the last, is one `WARN` naming the endpoint and the error;
//! the same failure again is silent; the first success after a failure is one
//! `INFO`. Exporting never stops: each batch is sent as it comes, so once a
//! collector takes them again the later spans arrive, and the batches it refused
//! in between are lost. The endpoint is shown as `scheme://host:port/path`
//! and the error is scrubbed, so a token in the address or the error stays out
//! of the log.

use std::fmt;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use opentelemetry_sdk::error::OTelSdkResult;
use opentelemetry_sdk::trace::{SpanData, SpanExporter};
use opentelemetry_sdk::Resource;

/// An exporter that reports its failures to the log once and tells the batch
/// processor every export went through, so the processor adds no line of its
/// own.
pub(crate) struct ReportOnce<E> {
    inner: E,
    endpoint: String,
    /// The failure last reported, while exports are failing; `None` while
    /// they work.
    failing: Mutex<Option<String>>,
}

impl<E> ReportOnce<E> {
    pub(crate) fn new(inner: E, endpoint: &str) -> Self {
        Self {
            inner,
            endpoint: config::plain_address(endpoint),
            failing: Mutex::new(None),
        }
    }

    /// Record the outcome of one export, and say it when it is news.
    fn note(&self, outcome: &OTelSdkResult) {
        let mut failing = self.failing.lock().unwrap_or_else(PoisonError::into_inner);
        match outcome {
            Ok(()) => {
                if failing.take().is_some() {
                    tracing::info!(endpoint = %self.endpoint, "telemetry export works again");
                }
            }
            Err(error) => {
                let mut error = error.to_string();
                redaction::scrub_text(&mut error);
                if failing.as_deref() != Some(error.as_str()) {
                    tracing::warn!(
                        endpoint = %self.endpoint,
                        error = %error,
                        "telemetry export failed, traces are not being exported; \
                         this is said once; spans are sent as they come, and the \
                         ones refused meanwhile are lost"
                    );
                    *failing = Some(error);
                }
            }
        }
    }
}

impl<E> fmt::Debug for ReportOnce<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReportOnce")
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

impl<E: SpanExporter> SpanExporter for ReportOnce<E> {
    async fn export(&self, batch: Vec<SpanData>) -> OTelSdkResult {
        let outcome = self.inner.export(batch).await;
        self.note(&outcome);
        // Reported above; an `Err` here would have the processor log it again.
        // A shut-down exporter is not a collector failure, and passes through.
        match outcome {
            Err(opentelemetry_sdk::error::OTelSdkError::AlreadyShutdown) => outcome,
            _ => Ok(()),
        }
    }

    fn shutdown_with_timeout(&self, timeout: Duration) -> OTelSdkResult {
        self.inner.shutdown_with_timeout(timeout)
    }

    fn force_flush(&self) -> OTelSdkResult {
        self.inner.force_flush()
    }

    fn set_resource(&mut self, resource: &Resource) {
        self.inner.set_resource(resource);
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;
    use opentelemetry_sdk::error::OTelSdkError;
    use std::fmt::Write as _;
    use std::future::Future;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::task::{Context, Poll, Waker};
    use tracing::field::{Field, Visit};
    use tracing_subscriber::layer::{Context as LayerContext, SubscriberExt as _};
    use tracing_subscriber::Layer;

    /// An exporter whose next results are scripted.
    #[derive(Debug)]
    struct Scripted {
        results: Mutex<Vec<OTelSdkResult>>,
        calls: AtomicUsize,
    }

    impl Scripted {
        fn new(mut results: Vec<OTelSdkResult>) -> Self {
            results.reverse();
            Self {
                results: Mutex::new(results),
                calls: AtomicUsize::new(0),
            }
        }
    }

    impl SpanExporter for Scripted {
        fn export(&self, _batch: Vec<SpanData>) -> impl Future<Output = OTelSdkResult> + Send {
            self.calls.fetch_add(1, Ordering::Relaxed);
            std::future::ready(self.results.lock().unwrap().pop().unwrap_or(Ok(())))
        }
    }

    /// Every event as `LEVEL message`, then its `endpoint` and `error` fields.
    #[derive(Clone, Default)]
    struct Lines(Arc<Mutex<Vec<String>>>);

    struct Fields(String);

    impl Visit for Fields {
        fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
            let _ = write!(self.0, " {}={value:?}", field.name());
        }
    }

    impl<S: tracing::Subscriber> Layer<S> for Lines {
        fn on_event(&self, event: &tracing::Event<'_>, _ctx: LayerContext<'_, S>) {
            let mut fields = Fields(event.metadata().level().to_string());
            event.record(&mut fields);
            let _ = write!(
                fields.0,
                " target={} event={}",
                event.metadata().target(),
                event.metadata().name()
            );
            self.0.lock().unwrap().push(fields.0);
        }
    }

    fn block_on<F: Future>(future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        let mut cx = Context::from_waker(Waker::noop());
        loop {
            if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
                return value;
            }
        }
    }

    fn refused() -> OTelSdkResult {
        Err(OTelSdkError::InternalFailure(
            "HTTP export failed with status code: 403".into(),
        ))
    }

    /// Run `results` through the wrapper and return what it logged.
    fn logged_for(results: Vec<OTelSdkResult>) -> (Vec<String>, Vec<OTelSdkResult>) {
        let count = results.len();
        let exporter = ReportOnce::new(Scripted::new(results), "http://127.0.0.1:5000/v1/traces");
        let lines = Lines::default();
        let subscriber = tracing_subscriber::registry().with(lines.clone());
        let outcomes = tracing::subscriber::with_default(subscriber, || {
            (0..count)
                .map(|_| block_on(exporter.export(Vec::new())))
                .collect::<Vec<_>>()
        });
        let logged = lines.0.lock().unwrap().clone();
        (logged, outcomes)
    }

    #[test]
    fn the_same_failure_is_said_once_and_exporting_goes_on() {
        let (logged, outcomes) = logged_for(vec![refused(), refused(), refused()]);

        assert_eq!(logged.len(), 1, "one line for three failures: {logged:?}");
        let line = &logged[0];
        assert!(line.starts_with("WARN"), "{line}");
        assert!(line.contains("http://127.0.0.1:5000/v1/traces"), "{line}");
        assert!(line.contains("status code: 403"), "{line}");
        assert!(line.contains("traces are not being exported"), "{line}");
        assert!(
            outcomes.iter().all(Result::is_ok),
            "the processor must not log a failure of its own"
        );
    }

    #[test]
    fn the_endpoint_is_shown_without_user_info_or_query() {
        let exporter = ReportOnce::new(
            Scripted::new(vec![Err(OTelSdkError::InternalFailure(
                "connection refused".into(),
            ))]),
            "https://u:p@collector.test:4318/v1/traces?token=SECRET-TOKEN",
        );
        let lines = Lines::default();
        let subscriber = tracing_subscriber::registry().with(lines.clone());
        tracing::subscriber::with_default(subscriber, || {
            let _ = block_on(exporter.export(Vec::new()));
        });
        let logged = lines.0.lock().unwrap().join("\n");
        assert!(
            logged.contains("https://collector.test:4318/v1/traces"),
            "{logged}"
        );
        for secret in ["SECRET-TOKEN", "u:p@"] {
            assert!(!logged.contains(secret), "{secret} in {logged}");
        }
    }

    #[test]
    fn a_different_failure_is_said_again() {
        let timeout = Err(OTelSdkError::Timeout(Duration::from_secs(5)));
        let (logged, _) = logged_for(vec![refused(), refused(), timeout, refused()]);

        assert_eq!(logged.len(), 3, "403, timeout, 403 again: {logged:?}");
    }

    #[test]
    fn working_again_is_said_once_and_a_new_failure_after_it_is_said_too() {
        let (logged, _) = logged_for(vec![refused(), Ok(()), Ok(()), refused()]);

        assert_eq!(logged.len(), 3, "{logged:?}");
        assert!(logged[0].starts_with("WARN"), "{}", logged[0]);
        assert!(logged[1].starts_with("INFO"), "{}", logged[1]);
        assert!(logged[1].contains("works again"), "{}", logged[1]);
        assert!(logged[2].starts_with("WARN"), "{}", logged[2]);
    }

    #[test]
    fn exports_that_work_say_nothing() {
        let (logged, outcomes) = logged_for(vec![Ok(()), Ok(())]);

        assert!(logged.is_empty(), "{logged:?}");
        assert!(outcomes.iter().all(Result::is_ok));
    }

    /// The real exporter against a collector that refuses every request with
    /// 403 (an `MLflow` on a file store): three exports are three requests, one
    /// line of ours, and none of the SDK's `ERROR` per export.
    #[test]
    fn a_collector_that_answers_403_costs_one_line_not_one_error_per_export() {
        use opentelemetry::trace::{Span as _, Tracer as _, TracerProvider as _};
        use std::io::{Read as _, Write as _};

        // The process's one subscriber: the SDK's processor logs on its own
        // thread, which a per-thread default would not see. It keeps warnings
        // and errors only, so it does not grow with every debug event.
        static LINES: std::sync::OnceLock<Lines> = std::sync::OnceLock::new();
        let lines = LINES.get_or_init(|| {
            let lines = Lines::default();
            tracing::subscriber::set_global_default(
                tracing_subscriber::registry().with(
                    lines
                        .clone()
                        .with_filter(tracing::level_filters::LevelFilter::WARN),
                ),
            )
            .expect("no other test installs a global subscriber");
            lines
        });

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/v1/traces", listener.local_addr().unwrap());
        let requests = Arc::new(AtomicUsize::new(0));
        let served = Arc::clone(&requests);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut buf = [0u8; 8192];
                let _ = stream.read(&mut buf);
                served.fetch_add(1, Ordering::Relaxed);
                let _ = stream.write_all(
                    b"HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                );
            }
        });

        let provider = crate::build_tracer_provider(&endpoint, "").expect("provider");
        let tracer = provider.tracer("test");
        for _ in 0..3 {
            tracer.start("a span").end();
            provider
                .force_flush()
                .expect("the processor sees no failure");
        }
        let exports = requests.load(Ordering::Relaxed);
        drop(provider);

        assert!(exports >= 2, "the exporter kept trying: {exports} requests");
        let logged = lines.0.lock().unwrap().clone();
        let ours: Vec<_> = logged.iter().filter(|l| l.contains(&endpoint)).collect();
        assert_eq!(ours.len(), 1, "{logged:?}");
        assert!(ours[0].contains("403"), "{ours:?}");
        let sdk_errors: Vec<_> = logged
            .iter()
            .filter(|l| l.contains("event=BatchSpanProcessor.ExportError"))
            .collect();
        assert!(sdk_errors.is_empty(), "{sdk_errors:?}");
    }

    #[test]
    fn a_shut_down_exporter_still_reports_it() {
        let (_, outcomes) = logged_for(vec![Err(OTelSdkError::AlreadyShutdown)]);

        assert!(matches!(outcomes[0], Err(OTelSdkError::AlreadyShutdown)));
    }
}
