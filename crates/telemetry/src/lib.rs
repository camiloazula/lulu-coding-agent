//! Tracing + OpenTelemetry bootstrap for the `lulu` binary.
//!
//! Two layers, one subscriber, both live-reloadable:
//!   1. `tracing-appender` daily-rolling file at `~/.lulu/logs/lulu.log`
//!      (JSON, non-blocking writer). Governed by [`config::LoggerSettings`]
//!      — an on/off toggle plus a tracing level filter.
//!   2. `tracing-opentelemetry` layer exporting spans over OTLP/HTTP to an
//!      OpenTelemetry sink (`MLflow`). Governed by [`config::TelemetrySettings`]
//!      — an on/off toggle plus an endpoint. Filtered by [`otlp_filter`] so it
//!      exports lulu's own spans and not the h2/hyper/mio networking internals
//!      (which would otherwise each land as an orphan trace).
//!
//! No stderr layer — the TUI owns the terminal. No environment variables —
//! every setting comes from the lulu config file. Run `tail -f
//! ~/.lulu/logs/lulu.log` for live console output.
//!
//! # Lifecycle
//!
//! Call [`init`] once at process start with the loaded [`config::Config`] and
//! hold the returned [`TelemetryGuard`] for the lifetime of `main()`. The
//! `/logger` and `/telemetry` slash commands mutate the config and then call
//! [`apply_logger`] / [`apply_telemetry`] to swap the live layers in place —
//! no restart required.
//!
//! # Span hierarchy emitted by `lulu`
//!
//! Illustrative — span names and nesting can drift as crates evolve; the
//! literal source of each span is the `tracing::*_span!` / `#[instrument]`
//! call cited below, not this diagram.
//!
//! ```text
//! session.turn          (engine, mlflow.spanType=AGENT)
//!  └─ agent.iteration   (agent crate, per model→tools tick)
//!     ├─ gen_ai.call     (providers crate, mlflow.spanType=LLM, usage + prompt/completion)
//!     └─ tool.<name>     (each capability tool, e.g. tool.read / tool.bash / tool.web_fetch)
//! ```
//!
//! # Smoke testing against `MLflow`
//!
//! `MLflow` 3.6+ ingests OTLP/HTTP traces at `/v1/traces` — but **only when
//! the server runs on a database backend store**. The default file-based
//! store does NOT support OTLP ingestion and returns HTTP 403.
//!
//! There is no default endpoint or experiment id — set both via the
//! `/telemetry` command. The experiment id must be the *numeric* id (sent
//! as the `x-mlflow-experiment-id` header); `MLflow` has no name-based
//! header. The `Default` experiment is id `0`.
//!
//! ```text
//! mlflow server --backend-store-uri sqlite:///mlflow.db \
//!               --host 127.0.0.1 --port 5000
//! # in lulu /telemetry:  endpoint      = http://127.0.0.1:5000/v1/traces
//! #                      experiment id = 0
//! ```
//!
//! Use `127.0.0.1`, NOT `localhost`: on macOS the `AirPlay` Receiver binds
//! `localhost:5000` (IPv6 `::1`) and answers OTLP requests with 403, which
//! looks exactly like an `MLflow` rejection. `127.0.0.1` forces IPv4 and
//! reaches the real server.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError};

use anyhow::{Context, Result};
use config::{Config, LoggerSettings, TelemetrySettings};
use opentelemetry::trace::TracerProvider as _;
use opentelemetry::KeyValue;
use opentelemetry_otlp::{Protocol, WithExportConfig, WithHttpConfig};
use opentelemetry_sdk::trace::{Sampler, TracerProvider};
use opentelemetry_sdk::Resource;
use tracing_appender::non_blocking::{NonBlocking, WorkerGuard};
use tracing_subscriber::fmt::format::FmtSpan;
use tracing_subscriber::layer::Identity;
use tracing_subscriber::prelude::*;
use tracing_subscriber::{reload, EnvFilter, Layer, Registry};

/// Service name advertised in the `OTel` `Resource`. `MLflow` displays this
/// as the experiment / trace source name.
const SERVICE_NAME: &str = "lulu";

/// A layer erased to a trait object so the file and OTLP layers share one
/// concrete type — required for [`reload::Handle`] to be nameable in a
/// `static`, and for both layers to be added with `S = Registry` via a
/// single `Vec<BoxLayer>`.
type BoxLayer = Box<dyn Layer<Registry> + Send + Sync>;
type ReloadHandle = reload::Handle<BoxLayer, Registry>;

/// Reload handle for the file layer (swapped on `/logger` changes).
static FILE_RELOAD: OnceLock<ReloadHandle> = OnceLock::new();
/// Reload handle for the OTLP layer (swapped on `/telemetry` changes).
static OTEL_RELOAD: OnceLock<ReloadHandle> = OnceLock::new();
/// The currently-installed tracer provider, kept so it can be shut down
/// (flushed) when the endpoint changes or the process exits.
static OTEL_PROVIDER: Mutex<Option<TracerProvider>> = Mutex::new(None);
/// The non-blocking file writer. Cloneable; stashed so [`apply_logger`] can
/// rebuild the file layer against the same worker thread.
static FILE_WRITER: OnceLock<NonBlocking> = OnceLock::new();

/// Directory holding the rolling log file: `~/.lulu/logs`.
fn log_dir() -> PathBuf {
    dirs_next::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".lulu")
        .join("logs")
}

/// Drop guard returned by [`init`]. Holds the `tracing-appender` worker guard
/// (flushes the file on drop) and, via [`Drop`], shuts down the OTLP batch
/// span processor so in-flight spans are flushed before the process exits.
pub struct TelemetryGuard {
    _file_guard: WorkerGuard,
}

impl Drop for TelemetryGuard {
    fn drop(&mut self) {
        if let Some(provider) = OTEL_PROVIDER
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            // Bounded by the shorter `DROP_SHUTDOWN_TIMEOUT`, not
            // `SHUTDOWN_TIMEOUT` — this runs synchronously on process exit
            // (it can't be detached: the whole point is flushing before the
            // process actually ends), and an 8s hang against a degraded OTLP
            // endpoint is far more noticeable on a `lulu -1` one-shot script
            // than mid-session. A few lost in-flight spans is an acceptable
            // trade for a snappier exit.
            shutdown_provider_with_timeout(provider, DROP_SHUTDOWN_TIMEOUT);
        }
    }
}

/// OTLP per-export network timeout. Without it a dead or black-holed
/// endpoint lets a single export hang indefinitely, which in turn makes
/// `shutdown()` (which drains pending exports) block forever.
const OTLP_EXPORT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Upper bound on how long [`apply_telemetry`]'s background shutdown thread
/// waits for the OLD provider to flush before abandoning it. Generous: that
/// wait no longer blocks the caller (see `apply_telemetry`), so there is no
/// UI cost to giving a degraded endpoint more time to drain.
const SHUTDOWN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

/// Shorter bound used only by [`TelemetryGuard::drop`] — see its doc comment.
const DROP_SHUTDOWN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// Flush and shut down a tracer provider without risking a deadlock, bounded
/// by `timeout`.
///
/// `TracerProvider::shutdown` blocks the calling thread until the Tokio
/// batch span processor drains. Called from [`Drop`] (which can run on a
/// Tokio worker) or from an async context, that block can deadlock — the
/// worker ends up waiting on the very batch task it would otherwise drive.
/// Running `shutdown()` on a dedicated OS thread (never a runtime worker)
/// and bounding the wait sidesteps this: a wedged flush is abandoned rather
/// than hanging teardown.
fn shutdown_provider_with_timeout(provider: TracerProvider, timeout: std::time::Duration) {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = provider.shutdown();
        let _ = tx.send(());
    });
    let _ = rx.recv_timeout(timeout);
}

/// [`shutdown_provider_with_timeout`] at the default [`SHUTDOWN_TIMEOUT`].
fn shutdown_provider(provider: TracerProvider) {
    shutdown_provider_with_timeout(provider, SHUTDOWN_TIMEOUT);
}

/// Initialize the global `tracing` subscriber from `cfg`. Installs a
/// rolling-file layer and an OTLP layer, both behind reload handles.
///
/// # Errors
/// Returns an error if the log directory can't be created, the OTLP exporter
/// fails to build, or a subscriber is already installed.
pub fn init(cfg: &Config) -> Result<TelemetryGuard> {
    let dir = log_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("creating log dir {}", dir.display()))?;

    let file_appender = tracing_appender::rolling::daily(&dir, "lulu.log");
    let (writer, file_guard) = tracing_appender::non_blocking(file_appender);
    let _ = FILE_WRITER.set(writer.clone());

    let file_layer = build_file_layer(writer, &cfg.logger);
    let (otel_layer, provider) = build_otel_layer(&cfg.telemetry)?;
    *OTEL_PROVIDER.lock().unwrap_or_else(PoisonError::into_inner) = provider;

    let (file_reload, file_handle) = reload::Layer::new(file_layer);
    let (otel_reload, otel_handle) = reload::Layer::new(otel_layer);
    let _ = FILE_RELOAD.set(file_handle);
    let _ = OTEL_RELOAD.set(otel_handle);

    // Adding both layers as one `Vec<BoxLayer>` gives them a uniform
    // `S = Registry`, which is what makes the reload handles' types
    // nameable in `static`s above.
    let layers: Vec<BoxLayer> = vec![Box::new(file_reload), Box::new(otel_reload)];

    Registry::default()
        .with(layers)
        .try_init()
        .context("installing global tracing subscriber")?;

    Ok(TelemetryGuard {
        _file_guard: file_guard,
    })
}

/// Live-swap the file logger layer to match `settings`. Called by the
/// `/logger` slash command after it writes the config. No-op if [`init`]
/// hasn't run.
pub fn apply_logger(settings: &LoggerSettings) {
    let (Some(handle), Some(writer)) = (FILE_RELOAD.get(), FILE_WRITER.get()) else {
        return;
    };
    let layer = build_file_layer(writer.clone(), settings);
    if let Err(e) = handle.reload(layer) {
        tracing::error!(error = %e, "failed to reload logger layer");
    }
}

/// Live-swap the OTLP layer to match `settings`. Rebuilds the tracer provider
/// when enabled (so an endpoint change takes effect), and shuts the previous
/// provider down so its queued spans are flushed. No-op if [`init`] hasn't
/// run.
pub fn apply_telemetry(settings: &TelemetrySettings) {
    let Some(handle) = OTEL_RELOAD.get() else {
        return;
    };
    match build_otel_layer(settings) {
        Ok((layer, provider)) => {
            if let Err(e) = handle.reload(layer) {
                tracing::error!(error = %e, "failed to reload telemetry layer");
                return;
            }
            // Swap the provider and flush the old one *after* the layer is
            // live, so no spans are dropped during the handover.
            let old = {
                let mut guard = OTEL_PROVIDER.lock().unwrap_or_else(PoisonError::into_inner);
                std::mem::replace(&mut *guard, provider)
            };
            if let Some(old) = old {
                // Detached: `shutdown_provider` blocks on its own
                // `recv_timeout` (up to `SHUTDOWN_TIMEOUT`), and the caller
                // here is the TUI's single key-handling/event-loop thread
                // (see `cli/panels/telemetry.rs`), which also services
                // rendering and input. Without this, changing the `/telemetry`
                // endpoint/toggle against a degraded OTLP endpoint freezes the
                // whole UI for up to 8s.
                std::thread::spawn(move || shutdown_provider(old));
            }
        }
        Err(e) => {
            tracing::error!(error = %e, "failed to build telemetry layer");
        }
    }
}

/// Build the file layer for the given settings. When disabled, returns a
/// no-op [`Identity`] layer so the slot in the subscriber stays valid.
fn build_file_layer(writer: NonBlocking, settings: &LoggerSettings) -> BoxLayer {
    if !settings.enabled() {
        return Box::new(Identity::new());
    }
    let filter = EnvFilter::try_new(settings.level()).unwrap_or_else(|_| EnvFilter::new("info"));
    let layer = tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_ansi(false)
        .with_target(true)
        .with_span_events(FmtSpan::CLOSE)
        .json()
        .with_filter(filter);
    Box::new(layer)
}

/// Build the OTLP layer for the given settings. Returns a no-op
/// [`Identity`] layer and `None` provider when telemetry is disabled OR no
/// endpoint is set (there is no default — the user supplies it via
/// `/telemetry`). Otherwise returns the live layer plus its provider.
fn build_otel_layer(settings: &TelemetrySettings) -> Result<(BoxLayer, Option<TracerProvider>)> {
    if !settings.enabled() || settings.endpoint().trim().is_empty() {
        return Ok((Box::new(Identity::new()), None));
    }
    let provider =
        build_tracer_provider(settings.endpoint().trim(), settings.experiment_id().trim())?;
    let tracer = provider.tracer(SERVICE_NAME);
    // WITHOUT this filter, `tracing-opentelemetry` exports EVERY span from EVERY
    // dependency: the h2/hyper/mio/reqwest internals (`FramedWrite::buffer`,
    // `reserve_capacity`, `Connection`, …) emit TRACE/DEBUG spans — many on
    // background tasks with no parent — so each lands in the backend as its own
    // orphan trace and litters the real `session.turn` tree. Keep lulu's own
    // spans (info) and silence the noisy library + exporter targets.
    let layer: BoxLayer = Box::new(
        tracing_opentelemetry::layer()
            .with_tracer(tracer)
            .with_filter(otlp_filter()),
    );
    Ok((layer, Some(provider)))
}

/// Span-export filter for the OTLP layer. Drops dependency-internal HTTP/async
/// plumbing spans (which would otherwise each become an orphan trace) while
/// keeping lulu's own instrumentation. The string is constant, so the parse
/// only fails on a programming error — fall back to a plain `info` filter.
fn otlp_filter() -> EnvFilter {
    EnvFilter::try_new(
        "info,h2=off,hyper=off,hyper_util=off,reqwest=off,mio=off,tower=off,\
         tokio_util=off,want=off,rustls=off,opentelemetry=off,opentelemetry_otlp=off,\
         opentelemetry_sdk=off,tonic=off",
    )
    .unwrap_or_else(|_| EnvFilter::new("info"))
}

fn build_tracer_provider(endpoint: &str, experiment_id: &str) -> Result<TracerProvider> {
    let mut exporter = opentelemetry_otlp::SpanExporter::builder()
        .with_http()
        .with_protocol(Protocol::HttpBinary)
        .with_endpoint(endpoint)
        .with_timeout(OTLP_EXPORT_TIMEOUT);
    if !experiment_id.is_empty() {
        // MLflow's OTLP endpoint routes a trace to an experiment via this
        // header — without it the server replies 403 Forbidden.
        exporter = exporter.with_headers(std::collections::HashMap::from([(
            "x-mlflow-experiment-id".to_string(),
            experiment_id.to_string(),
        )]));
    }
    let exporter = exporter.build().context("building OTLP span exporter")?;

    let resource = Resource::new(vec![
        KeyValue::new("service.name", SERVICE_NAME),
        KeyValue::new("service.version", env!("CARGO_PKG_VERSION")),
    ]);

    Ok(TracerProvider::builder()
        .with_batch_exporter(exporter, opentelemetry_sdk::runtime::Tokio)
        .with_sampler(Sampler::AlwaysOn)
        .with_resource(resource)
        .build())
}

#[cfg(test)]
mod tests {
    use super::*;
    use config::{LoggerSettings, TelemetrySettings};

    #[test]
    fn build_file_layer_disabled_is_identity() {
        // A disabled logger must still yield a usable (no-op) layer so the
        // subscriber slot stays valid for a later live re-enable.
        let appender = tracing_appender::rolling::daily(std::env::temp_dir(), "lulu-test.log");
        let (writer, _guard) = tracing_appender::non_blocking(appender);
        let settings = LoggerSettings {
            enabled: Some(false),
            level: Some("info".into()),
        };
        // Just exercising the builder path — must not panic.
        let _layer = build_file_layer(writer, &settings);
    }

    #[test]
    fn build_file_layer_bad_level_falls_back() {
        let appender = tracing_appender::rolling::daily(std::env::temp_dir(), "lulu-test.log");
        let (writer, _guard) = tracing_appender::non_blocking(appender);
        let settings = LoggerSettings {
            enabled: Some(true),
            level: Some("!!!not-a-level!!!".into()),
        };
        // An invalid directive must fall back rather than panic.
        let _layer = build_file_layer(writer, &settings);
    }

    #[test]
    fn build_otel_layer_disabled_yields_no_provider() {
        let settings = TelemetrySettings {
            enabled: Some(false),
            endpoint: Some("http://127.0.0.1:5000/v1/traces".into()),
            experiment_id: None,
            capture_payloads: Some(true),
        };
        let (_layer, provider) = build_otel_layer(&settings).expect("disabled build");
        assert!(
            provider.is_none(),
            "disabled telemetry must not build a provider"
        );
    }

    #[test]
    fn build_otel_layer_empty_endpoint_yields_no_provider() {
        // enabled=true but no endpoint set — export must stay off rather
        // than handing a blank URL to the OTLP exporter.
        let settings = TelemetrySettings {
            enabled: Some(true),
            endpoint: None,
            experiment_id: None,
            capture_payloads: Some(true),
        };
        let (_layer, provider) = build_otel_layer(&settings).expect("empty-endpoint build");
        assert!(
            provider.is_none(),
            "an empty endpoint must not build a provider"
        );
    }

    // The batch span processor spawns a background task on the Tokio
    // runtime, so provider construction must run inside one.
    #[tokio::test(flavor = "multi_thread")]
    async fn build_otel_layer_enabled_builds_provider() {
        // A non-empty experiment_id exercises the x-mlflow-experiment-id
        // header path of the exporter builder.
        let settings = TelemetrySettings {
            enabled: Some(true),
            endpoint: Some("http://127.0.0.1:5000/v1/traces".into()),
            experiment_id: Some("0".into()),
            capture_payloads: Some(true),
        };
        // The HTTP exporter builds lazily — no network call here, so this
        // succeeds even without a live MLflow.
        let (_layer, provider) = build_otel_layer(&settings).expect("enabled build");
        assert!(
            provider.is_some(),
            "enabled telemetry must build a provider"
        );
        // We don't call shutdown_provider(p) here because flushing spans to a non-existent
        // endpoint adds unnecessary timeout delays. Simply dropping the provider is sufficient for the test.
    }

    #[test]
    fn apply_helpers_are_safe_before_init() {
        // Calling the live-reload helpers before init() must be a quiet
        // no-op, not a panic.
        apply_logger(&LoggerSettings::default());
        apply_telemetry(&TelemetrySettings::default());
    }
}
