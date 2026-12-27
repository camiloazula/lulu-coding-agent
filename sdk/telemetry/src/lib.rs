//! Tracing + OpenTelemetry bootstrap for the `lulu` binary.
//!
//! Two layers, one subscriber, both live-reloadable:
//!   1. A daily-rolling file `lulu.log.YYYY-MM-DD` in the log directory (JSON,
//!      `tracing-appender` non-blocking writer over an owner-private
//!      `PrivateDailyAppender`). Governed by [`config::LoggerSettings`]
//!      — an on/off toggle plus a tracing level filter. The log directory and
//!      every log file are owner-only (`0700` / `0600`) because tool payloads
//!      can land in them. The opt-in raw model stream captures
//!      ([`append_raw_stream`], `lulu.raw.YYYY-MM-DD`) share the directory,
//!      the modes and the retention prune.
//!   2. `tracing-opentelemetry` layer exporting spans over OTLP/HTTP to an
//!      OpenTelemetry sink (`MLflow`). Governed by [`config::TelemetrySettings`]
//!      — an on/off toggle plus an endpoint. Filtered by `otlp_filter` so it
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
//! the log directory (lulu uses `~/.lulu/logs`, see
//! [`config::StorageDirs::lulu_home`]), and hold the returned
//! [`TelemetryGuard`] for the lifetime of `main()`. The `/logger` and `/telemetry` slash commands mutate the config and then call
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
//! session.turn          (agent crate, session layer, mlflow.spanType=AGENT)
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
//!               --host 127.0.0.1 --port 5001
//! # in lulu /telemetry:  endpoint      = http://127.0.0.1:5001/v1/traces
//! #                      experiment id = 0
//! ```
//!
//! Do not use port 5000 (`MLflow`'s own default) or 7000 on macOS: the
//! `AirPlay` Receiver (`ControlCenter`) listens on both, on IPv4 and IPv6,
//! and answers OTLP requests with 403, which looks exactly like an `MLflow`
//! rejection. Pick a free port such as 5001, or turn the receiver off in
//! System Settings › General › `AirDrop & Handoff`.
//!
//! Use `127.0.0.1`, not `localhost`: `localhost` may resolve to `::1`
//! first, and a server bound to `127.0.0.1` does not answer there.
//!
//! A 403 that says `Invalid Host header` is `MLflow`'s own host check: by
//! default it answers to localhost and private addresses, and refuses most
//! other names. A lulu that reaches it by one (from a container, say) needs
//! that name, with its port, in the server's list: `--allowed-hosts
//! "host.docker.internal:5001,localhost:*"`.

mod daily_appender;
mod error;
mod guard;
mod report;

pub use error::TelemetryError;
pub use guard::TelemetryGuard;

use daily_appender::{prune_old_logs, PrivateDailyAppender, RAW_STREAM_FILE_PREFIX};

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use config::{Config, LoggerSettings, TelemetrySettings};
use opentelemetry::trace::TracerProvider as _;
use opentelemetry::KeyValue;
use opentelemetry_otlp::{Protocol, WithExportConfig, WithHttpConfig};
use opentelemetry_sdk::trace::{Sampler, SdkTracerProvider};
use opentelemetry_sdk::Resource;
use poisoned_lock::RecoverPoisonedLock;
use tracing_appender::non_blocking::NonBlocking;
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
type FilterReloadHandle = reload::Handle<EnvFilter, Registry>;

/// Reload handle for the file layer's filter (swapped on `/logger` changes).
static FILE_FILTER_RELOAD: OnceLock<FilterReloadHandle> = OnceLock::new();
/// Reload handle for the unfiltered OTLP layer (swapped on `/telemetry` changes).
static OTEL_RELOAD: OnceLock<ReloadHandle> = OnceLock::new();
/// The currently-installed tracer provider, kept so it can be shut down
/// (flushed) when the endpoint changes or the process exits.
static OTEL_PROVIDER: Mutex<Option<SdkTracerProvider>> = Mutex::new(None);
/// The log retention the file appender reads at each rollover (updated on
/// `/logger` changes).
static LOG_RETENTION_DAYS: OnceLock<Arc<AtomicU32>> = OnceLock::new();
/// The directory [`init`] was given (lulu's is `~/.lulu/logs`). The raw
/// stream captures land there too.
static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Save one model response's raw stream, as the server sent it, to today's
/// `lulu.raw.YYYY-MM-DD` in the log directory [`init`] was given. This is the
/// sink behind the opt-in `logger.capture_raw_streams` (the binary installs it
/// with `providers::set_raw_stream_sink`); replies can contain code and
/// secrets, so the file is owner-only and pruned with the logs after
/// `logger.retention_days`. Before [`init`] there is no log directory and
/// nothing is saved. A failure is logged and otherwise ignored.
pub fn append_raw_stream(label: &str, bytes: &[u8]) {
    let Some(dir) = LOG_DIR.get() else {
        return;
    };
    let retention = LOG_RETENTION_DAYS
        .get()
        .map(|days| days.load(Ordering::Relaxed));
    if let Err(error) = append_raw_stream_in(dir, chrono::Utc::now(), retention, label, bytes) {
        tracing::warn!(error = %error, "could not save a raw model stream");
    }
}

/// [`append_raw_stream`] into `dir` at `now`. Opening a new day's file prunes
/// the directory first when a retention is known, so captures age out even
/// when nothing else rolls the log over.
fn append_raw_stream_in(
    dir: &Path,
    now: chrono::DateTime<chrono::Utc>,
    retention_days: Option<u32>,
    label: &str,
    bytes: &[u8],
) -> std::io::Result<()> {
    use std::io::Write as _;

    secure_storage::ensure_private_dir(dir)?;
    let path = dir.join(format!(
        "{RAW_STREAM_FILE_PREFIX}.{}",
        now.format("%Y-%m-%d")
    ));
    if let Some(days) = retention_days.filter(|_| !path.exists()) {
        prune_old_logs(dir, now.date_naive(), days);
    }
    let mut record = format!(
        "--- {} {label} ({} bytes)\n",
        now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        bytes.len()
    )
    .into_bytes();
    record.extend_from_slice(bytes);
    if !bytes.ends_with(b"\n") {
        record.push(b'\n');
    }
    record.extend_from_slice(b"--- end\n");
    // The whole record goes out in one append, not chunk by chunk as it
    // streamed, so two responses captured at once stay separate records.
    secure_storage::open_private_append(&path)?.write_all(&record)
}

/// OTLP per-export network timeout. Without it a dead or black-holed
/// endpoint lets a single export hang indefinitely, which in turn makes
/// `shutdown()` (which drains pending exports) block forever.
const OTLP_EXPORT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Upper bound on how long [`apply_telemetry`] lets the OLD provider flush
/// before abandoning it.
const SHUTDOWN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

/// Flush and shut down a tracer provider, bounded by `timeout`.
fn shutdown_provider(provider: SdkTracerProvider, timeout: std::time::Duration) {
    if let Err(error) = provider.shutdown_with_timeout(timeout) {
        tracing::warn!(error = %error, "failed to shut down telemetry provider cleanly");
    }
}

/// Initialize the global `tracing` subscriber from `cfg`, logging into
/// `log_dir` (lulu passes `config::StorageDirs::lulu_home().logs()`).
/// Installs a rolling-file layer and an OTLP layer, both behind reload
/// handles. The subscriber is process-wide, so the first call's directory is
/// the one used.
///
/// The OTLP export is optional: an exporter that cannot be built (a machine
/// with no system certificate store) leaves this run without it, says
/// why in the log and in [`TelemetryGuard::export_notice`], and the run goes
/// on, as it does when a built exporter's endpoint is down.
///
/// # Errors
/// [`TelemetryError::LogDir`] if the log directory can't be created,
/// [`TelemetryError::Subscriber`] if a subscriber is already installed.
pub fn init(cfg: &Config, log_dir: &Path) -> Result<TelemetryGuard, TelemetryError> {
    let dir = log_dir.to_path_buf();
    secure_storage::ensure_private_dir(&dir).map_err(|error| TelemetryError::LogDir {
        dir: dir.clone(),
        error,
    })?;
    let _ = LOG_DIR.set(dir.clone());

    let retention = LOG_RETENTION_DAYS
        .get_or_init(|| Arc::new(AtomicU32::new(cfg.logger.retention_days())))
        .clone();
    retention.store(cfg.logger.retention_days(), Ordering::Relaxed);
    let (writer, file_guard) =
        tracing_appender::non_blocking(PrivateDailyAppender::new(dir, retention));

    let file_layer = build_file_layer(writer);
    let (otel_layer, provider, export_error) = otel_layer_or_off(&cfg.telemetry);
    *OTEL_PROVIDER.lock().recover_poisoned() = provider;

    // `tracing-subscriber` assigns per-layer filter IDs only when the subscriber
    // is built. Keep every `with_filter(...)` wrapper stable, and reload the
    // filter or the unfiltered inner layer instead of reloading a fresh
    // `Filtered` layer (which would have no registered FilterId and can panic).
    let (file_filter, file_filter_handle) = reload::Layer::new(logger_filter(&cfg.logger));
    let (otel_reload, otel_handle) = reload::Layer::new(otel_layer);
    let file_layer = file_layer.with_filter(file_filter);
    let otel_layer = otel_reload.with_filter(otlp_filter());
    let _ = FILE_FILTER_RELOAD.set(file_filter_handle);
    let _ = OTEL_RELOAD.set(otel_handle);

    // Adding both layers as one `Vec<BoxLayer>` gives them a uniform
    // `S = Registry`, which is what makes the reload handles' types
    // nameable in `static`s above.
    let layers: Vec<BoxLayer> = vec![Box::new(file_layer), Box::new(otel_layer)];

    Registry::default()
        .with(layers)
        .try_init()
        .map_err(|error| TelemetryError::Subscriber { error })?;

    // Said once the file layer is up, so the log holds it.
    if let Some(error) = &export_error {
        tracing::error!(error = %error, "telemetry export is off for this run");
    }
    Ok(TelemetryGuard {
        _file_guard: file_guard,
        export_notice: export_error.as_deref().map(export_off_notice),
    })
}

/// The OTLP layer for `settings`, or none when its exporter cannot be built:
/// then also the reason, for the log and the notice.
fn otel_layer_or_off(
    settings: &TelemetrySettings,
) -> (BoxLayer, Option<SdkTracerProvider>, Option<String>) {
    match build_otel_layer(settings) {
        Ok((layer, provider)) => (layer, provider, None),
        Err(error) => (Box::new(Identity::new()), None, Some(error.with_causes())),
    }
}

/// What a frontend says when the configured export is off for a run.
fn export_off_notice(error: &str) -> String {
    format!("Telemetry export is off for this run ({error}). The log file is still written.")
}

/// Live-swap the file logger layer to match `settings`. Called by the
/// `/logger` slash command after it writes the config. No-op if [`init`]
/// hasn't run.
pub fn apply_logger(settings: &LoggerSettings) {
    if let Some(retention) = LOG_RETENTION_DAYS.get() {
        retention.store(settings.retention_days(), Ordering::Relaxed);
    }
    let Some(handle) = FILE_FILTER_RELOAD.get() else {
        return;
    };
    if let Err(error) = handle.reload(logger_filter(settings)) {
        tracing::error!(error = %error, "failed to reload logger filter");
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
            if let Err(error) = handle.reload(layer) {
                tracing::error!(error = %error, "failed to reload telemetry layer");
                return;
            }
            // Swap the provider and flush the old one *after* the layer is
            // live, so no spans are dropped during the handover.
            let old = {
                let mut guard = OTEL_PROVIDER.lock().recover_poisoned();
                std::mem::replace(&mut *guard, provider)
            };
            if let Some(old) = old {
                // Detached so a degraded OTLP endpoint does not freeze the
                // TUI event loop while the old provider performs its bounded
                // flush.
                std::thread::spawn(move || shutdown_provider(old, SHUTDOWN_TIMEOUT));
            }
        }
        Err(error) => {
            tracing::error!(error = %error, "failed to build telemetry layer");
        }
    }
}

/// Build the file layer. Enable/level changes are handled by reloading the
/// stable filter wrapped around this layer, not by swapping the filtered layer.
fn build_file_layer(writer: NonBlocking) -> BoxLayer {
    let layer = tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_ansi(false)
        .with_target(true)
        .with_span_events(FmtSpan::CLOSE)
        .json();
    Box::new(layer)
}

fn logger_filter(settings: &LoggerSettings) -> EnvFilter {
    if !settings.enabled() {
        return EnvFilter::new("off");
    }
    let level = settings.level();
    // rmcp's transport worker logs a server it cannot reach as an `ERROR` with
    // the whole `reqwest` error, at every start; `capability-mcp` says the same
    // thing once, with the server's name and address. A level that names rmcp
    // is the user asking for it, and is left alone.
    let mut level = if level.contains("rmcp") {
        level.to_string()
    } else {
        format!("{level},{RMCP_WORKER_TARGET}=off")
    };
    // `debug` and `trace` mean lulu's own detail, but a bare level reaches
    // every crate: the HTTP stack and the file walker then write thousands of
    // lines a search (one `repo_map` walk logged 1,845), which bury lulu's own
    // and made one day's log 104 MB. They stay at `warn` unless the user
    // names a target, which says they know what they are asking for.
    if is_bare_verbose_level(settings.level()) {
        for target in NOISY_TARGETS {
            level.push(',');
            level.push_str(target);
            level.push_str("=warn");
        }
    }
    EnvFilter::try_new(&level)
        .unwrap_or_else(|_| EnvFilter::new(format!("info,{RMCP_WORKER_TARGET}=off")))
}

/// The dependency targets [`logger_filter`] holds at `warn` under a bare
/// `debug` or `trace`: the HTTP stack, the file walker, the OTLP exporter and
/// what they sit on.
const NOISY_TARGETS: [&str; 14] = [
    "hyper_util",
    "hyper",
    "reqwest",
    "h2",
    "rustls",
    "tower",
    "want",
    "mio",
    "tokio_util",
    "ignore",
    "globset",
    "opentelemetry",
    "opentelemetry_sdk",
    "opentelemetry_otlp",
];

/// Whether `level` is `debug` or `trace` and names no target: no `target=level`
/// directive, no list. Anything else is the user's own filter.
fn is_bare_verbose_level(level: &str) -> bool {
    let level = level.trim();
    level.eq_ignore_ascii_case("debug") || level.eq_ignore_ascii_case("trace")
}

/// The rmcp target [`logger_filter`] keeps out of the log unless asked for.
const RMCP_WORKER_TARGET: &str = "rmcp::transport::worker";

/// Build the OTLP layer for the given settings. Returns a no-op
/// [`Identity`] layer and `None` provider when telemetry is disabled OR no
/// endpoint is set (there is no default — the user supplies it via
/// `/telemetry`). Otherwise returns the live, unfiltered layer plus its provider.
fn build_otel_layer(
    settings: &TelemetrySettings,
) -> Result<(BoxLayer, Option<SdkTracerProvider>), TelemetryError> {
    if !settings.enabled() || settings.endpoint().trim().is_empty() {
        return Ok((Box::new(Identity::new()), None));
    }
    let provider =
        build_tracer_provider(settings.endpoint().trim(), settings.experiment_id().trim())?;
    let tracer = provider.tracer(SERVICE_NAME);
    let layer: BoxLayer = Box::new(tracing_opentelemetry::layer().with_tracer(tracer));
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

fn build_tracer_provider(
    endpoint: &str,
    experiment_id: &str,
) -> Result<SdkTracerProvider, TelemetryError> {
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
    let exporter = exporter
        .build()
        .map_err(|error| TelemetryError::Exporter { error })?;

    let resource = Resource::builder()
        .with_service_name(SERVICE_NAME)
        .with_attributes([KeyValue::new("service.version", env!("CARGO_PKG_VERSION"))])
        .build();

    Ok(SdkTracerProvider::builder()
        // Said once in the log, not once per export (see `report`).
        .with_batch_exporter(report::ReportOnce::new(exporter, endpoint))
        .with_sampler(Sampler::AlwaysOn)
        .with_resource(resource)
        .build())
}

#[cfg(test)]
mod tests;
