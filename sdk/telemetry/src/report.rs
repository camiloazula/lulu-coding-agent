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
use std::sync::Mutex;
use std::time::Duration;

use opentelemetry_sdk::error::OTelSdkResult;
use opentelemetry_sdk::trace::{SpanData, SpanExporter};
use opentelemetry_sdk::Resource;
use poisoned_lock::RecoverPoisonedLock;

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
        let mut failing = self.failing.lock().recover_poisoned();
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
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ReportOnce")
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
mod tests;
