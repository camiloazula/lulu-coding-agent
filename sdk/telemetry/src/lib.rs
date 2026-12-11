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

mod report;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use anyhow::{Context, Result};
use config::{Config, LoggerSettings, TelemetrySettings};
use opentelemetry::trace::TracerProvider as _;
use opentelemetry::KeyValue;
use opentelemetry_otlp::{Protocol, WithExportConfig, WithHttpConfig};
use opentelemetry_sdk::trace::{Sampler, SdkTracerProvider};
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

/// File-name prefix of the daily log files: `lulu.log.YYYY-MM-DD`.
const LOG_FILE_PREFIX: &str = "lulu.log";

/// File-name prefix of the daily raw model stream captures
/// (`logger.capture_raw_streams`): `lulu.raw.YYYY-MM-DD`.
const RAW_STREAM_FILE_PREFIX: &str = "lulu.raw";

/// Every daily file the retention prune manages.
const DAILY_FILE_PREFIXES: &[&str] = &[LOG_FILE_PREFIX, RAW_STREAM_FILE_PREFIX];

/// Daily-rolling log writer whose files are owner-private.
///
/// `tracing_appender::rolling::daily` opens each day's file with the umask
/// default (`0644`), which left prompts, tool arguments and tool output in the
/// JSON log readable by every local account. This keeps the same
/// `lulu.log.YYYY-MM-DD` naming (UTC day, like the upstream appender) but
/// opens every file through [`secure_storage::open_private_append`], so the
/// `0600` mode is applied at creation rather than fixed up afterwards. Runs
/// on the `non_blocking` worker thread, so the per-write day check is off the
/// hot path.
///
/// Files older than the retention window (`logger.retention_days`, read live
/// from `retention` so `/logger` changes apply without a restart) are deleted
/// when the appender is created and at every day rollover.
struct PrivateDailyAppender {
    dir: PathBuf,
    day: String,
    file: Option<std::fs::File>,
    retention: Arc<AtomicU32>,
}

impl PrivateDailyAppender {
    fn new(dir: PathBuf, retention: Arc<AtomicU32>) -> Self {
        prune_old_logs(
            &dir,
            chrono::Utc::now().date_naive(),
            retention.load(Ordering::Relaxed),
        );
        Self {
            dir,
            day: String::new(),
            file: None,
            retention,
        }
    }

    fn current_day() -> String {
        chrono::Utc::now().format("%Y-%m-%d").to_string()
    }

    /// The open handle for today's file, rolling over when the UTC day has
    /// changed. A failed open leaves no handle, so the next write retries
    /// instead of wedging on a stale one.
    fn current_file(&mut self) -> std::io::Result<&mut std::fs::File> {
        let day = Self::current_day();
        let file = match self.file.take() {
            Some(file) if self.day == day => file,
            _ => {
                // A new day (not the first open, which `new` already pruned
                // for): the oldest file has aged out of the window.
                if !self.day.is_empty() && self.day != day {
                    prune_old_logs(
                        &self.dir,
                        chrono::Utc::now().date_naive(),
                        self.retention.load(Ordering::Relaxed),
                    );
                }
                let path = self.dir.join(format!("{LOG_FILE_PREFIX}.{day}"));
                let file = secure_storage::open_private_append(&path)?;
                self.day = day;
                file
            }
        };
        Ok(self.file.insert(file))
    }
}

/// Delete the daily log files in `dir` dated more than `retention_days`
/// before `today`; `0` keeps everything. Only regular files named
/// `lulu.log.YYYY-MM-DD` or `lulu.raw.YYYY-MM-DD` are touched: symlinks, directories, and any other
/// name are left alone. Best-effort: a file that cannot be removed is
/// skipped.
fn prune_old_logs(dir: &Path, today: chrono::NaiveDate, retention_days: u32) {
    if retention_days == 0 {
        return;
    }
    let Some(cutoff) = today.checked_sub_days(chrono::Days::new(u64::from(retention_days))) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        // `DirEntry::file_type` does not follow symlinks.
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let name = entry.file_name();
        let Some(date) = name
            .to_str()
            .and_then(|name| {
                DAILY_FILE_PREFIXES
                    .iter()
                    .find_map(|prefix| name.strip_prefix(prefix))
            })
            .and_then(|rest| rest.strip_prefix('.'))
            .filter(|date| date.len() == "YYYY-MM-DD".len())
            .and_then(|date| chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok())
        else {
            continue;
        };
        if date < cutoff {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

impl std::io::Write for PrivateDailyAppender {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.current_file()?.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self.file.as_mut() {
            Some(file) => file.flush(),
            None => Ok(()),
        }
    }
}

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

/// Drop guard returned by [`init`]. Holds the `tracing-appender` worker guard
/// (flushes the file on drop) and, via [`Drop`], shuts down the OTLP batch
/// span processor so in-flight spans are flushed before the process exits.
pub struct TelemetryGuard {
    _file_guard: WorkerGuard,
    /// Why the configured OTLP export is off for this run, as a notice.
    export_notice: Option<String>,
}

impl TelemetryGuard {
    /// The notice a frontend shows when telemetry was configured but its
    /// exporter could not be built, so this run exports nothing (the log file
    /// is still written). `None` when export runs or was never configured.
    #[must_use]
    pub fn export_notice(&self) -> Option<&str> {
        self.export_notice.as_deref()
    }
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
            shutdown_provider(provider, DROP_SHUTDOWN_TIMEOUT);
        }
    }
}

/// OTLP per-export network timeout. Without it a dead or black-holed
/// endpoint lets a single export hang indefinitely, which in turn makes
/// `shutdown()` (which drains pending exports) block forever.
const OTLP_EXPORT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Upper bound on how long [`apply_telemetry`] lets the OLD provider flush
/// before abandoning it.
const SHUTDOWN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

/// Shorter bound used only by [`TelemetryGuard::drop`] — see its doc comment.
const DROP_SHUTDOWN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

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
/// with no system certificate store, #776) leaves this run without it, says
/// why in the log and in [`TelemetryGuard::export_notice`], and the run goes
/// on, as it does when a built exporter's endpoint is down.
///
/// # Errors
/// Returns an error if the log directory can't be created or a subscriber is
/// already installed.
pub fn init(cfg: &Config, log_dir: &Path) -> Result<TelemetryGuard> {
    let dir = log_dir.to_path_buf();
    secure_storage::ensure_private_dir(&dir)
        .with_context(|| format!("creating log dir {}", dir.display()))?;
    let _ = LOG_DIR.set(dir.clone());

    let retention = LOG_RETENTION_DAYS
        .get_or_init(|| Arc::new(AtomicU32::new(cfg.logger.retention_days())))
        .clone();
    retention.store(cfg.logger.retention_days(), Ordering::Relaxed);
    let (writer, file_guard) =
        tracing_appender::non_blocking(PrivateDailyAppender::new(dir, retention));

    let file_layer = build_file_layer(writer);
    let (otel_layer, provider, export_error) = otel_layer_or_off(&cfg.telemetry);
    *OTEL_PROVIDER.lock().unwrap_or_else(PoisonError::into_inner) = provider;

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
        .context("installing global tracing subscriber")?;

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
        Err(error) => (Box::new(Identity::new()), None, Some(format!("{error:#}"))),
    }
}

/// What a frontend says when the configured export is off for a run.
fn export_off_notice(error: &str) -> String {
    format!("Telemetry export is off for this run ({error}). The log file is still written.")
}

/// Live-swap the file logger layer to match `settings`. Called by the
/// `/logger` slash command after it writes the config. No-op if [`init`]
/// hasn't run.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn apply_logger(settings: &LoggerSettings) {
    if let Some(retention) = LOG_RETENTION_DAYS.get() {
        retention.store(settings.retention_days(), Ordering::Relaxed);
    }
    let Some(handle) = FILE_FILTER_RELOAD.get() else {
        return;
    };
    if let Err(e) = handle.reload(logger_filter(settings)) {
        tracing::error!(error = %e, "failed to reload logger filter");
    }
}

/// Live-swap the OTLP layer to match `settings`. Rebuilds the tracer provider
/// when enabled (so an endpoint change takes effect), and shuts the previous
/// provider down so its queued spans are flushed. No-op if [`init`] hasn't
/// run.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
                // Detached so a degraded OTLP endpoint does not freeze the
                // TUI event loop while the old provider performs its bounded
                // flush.
                std::thread::spawn(move || shutdown_provider(old, SHUTDOWN_TIMEOUT));
            }
        }
        Err(e) => {
            tracing::error!(error = %e, "failed to build telemetry layer");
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
fn build_otel_layer(settings: &TelemetrySettings) -> Result<(BoxLayer, Option<SdkTracerProvider>)> {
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

fn build_tracer_provider(endpoint: &str, experiment_id: &str) -> Result<SdkTracerProvider> {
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
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;
    use config::{LoggerSettings, TelemetrySettings};

    fn appender_in(dir: &Path) -> PrivateDailyAppender {
        PrivateDailyAppender::new(dir.to_path_buf(), Arc::new(AtomicU32::new(14)))
    }

    /// Seed `dir` with dated log files, an unrelated file, and look-alikes
    /// that are not regular dated files; returns the names of the dated ones
    /// as `(days before today, name)`.
    fn seed_logs(dir: &Path, today: chrono::NaiveDate) -> Vec<(u64, String)> {
        let dated: Vec<(u64, String)> = [0, 1, 14, 15, 40]
            .into_iter()
            .map(|age| {
                let day = today - chrono::Days::new(age);
                (age, format!("{LOG_FILE_PREFIX}.{}", day.format("%Y-%m-%d")))
            })
            .collect();
        for (_, name) in &dated {
            std::fs::write(dir.join(name), "{}\n").unwrap();
        }
        std::fs::write(dir.join("notes.txt"), "keep").unwrap();
        std::fs::write(
            dir.join(format!("{LOG_FILE_PREFIX}.2001-01-01.bak")),
            "keep",
        )
        .unwrap();
        std::fs::write(dir.join(format!("{LOG_FILE_PREFIX}.not-a-date")), "keep").unwrap();
        std::fs::create_dir(dir.join(format!("{LOG_FILE_PREFIX}.2001-01-02"))).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            dir.join("notes.txt"),
            dir.join(format!("{LOG_FILE_PREFIX}.2001-01-03")),
        )
        .unwrap();
        dated
    }

    fn names_in(dir: &Path) -> std::collections::BTreeSet<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn pruning_removes_only_dated_log_files_past_retention() {
        let dir = tempfile::tempdir().expect("tempdir");
        let today = chrono::NaiveDate::from_ymd_opt(2026, 9, 25).unwrap();
        let dated = seed_logs(dir.path(), today);
        let before = names_in(dir.path());

        prune_old_logs(dir.path(), today, 14);

        let after = names_in(dir.path());
        for (age, name) in &dated {
            assert_eq!(after.contains(name), *age <= 14, "{name} ({age} days old)");
        }
        let removed: Vec<_> = before.difference(&after).collect();
        assert_eq!(
            removed.len(),
            2,
            "only the 15- and 40-day files: {removed:?}"
        );
    }

    #[test]
    fn zero_retention_keeps_every_log_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let today = chrono::NaiveDate::from_ymd_opt(2026, 9, 25).unwrap();
        seed_logs(dir.path(), today);
        let before = names_in(dir.path());

        prune_old_logs(dir.path(), today, 0);

        assert_eq!(names_in(dir.path()), before);
    }

    #[test]
    fn a_new_appender_prunes_with_the_live_retention() {
        let dir = tempfile::tempdir().expect("tempdir");
        let today = chrono::Utc::now().date_naive();
        let dated = seed_logs(dir.path(), today);
        let retention = Arc::new(AtomicU32::new(0));

        let _kept = PrivateDailyAppender::new(dir.path().to_path_buf(), retention.clone());
        assert!(dated.iter().all(|(_, name)| dir.path().join(name).exists()));

        // A retention change (what `apply_logger` stores) applies to the
        // next prune without rebuilding anything.
        retention.store(1, Ordering::Relaxed);
        let _pruned = PrivateDailyAppender::new(dir.path().to_path_buf(), retention);
        for (age, name) in &dated {
            assert_eq!(dir.path().join(name).exists(), *age <= 1, "{name}");
        }
    }

    #[test]
    fn raw_stream_captures_are_framed_and_appended_to_todays_file() {
        let root = tempfile::tempdir().expect("tempdir");
        let dir = root.path().join("logs");
        let now = chrono::DateTime::parse_from_rfc3339("2026-09-25T21:23:32Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        append_raw_stream_in(
            &dir,
            now,
            None,
            "anthropic http://x/v1/messages",
            b"data: a\n\n",
        )
        .expect("first capture");
        append_raw_stream_in(&dir, now, None, "openai http://y", b"data: b").expect("second");

        let saved = std::fs::read_to_string(dir.join("lulu.raw.2026-09-25")).expect("raw file");
        assert_eq!(
            saved,
            "--- 2026-09-25T21:23:32.000Z anthropic http://x/v1/messages (9 bytes)\n\
             data: a\n\n--- end\n\
             --- 2026-09-25T21:23:32.000Z openai http://y (7 bytes)\n\
             data: b\n--- end\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn raw_stream_captures_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().expect("tempdir");
        let dir = root.path().join("logs");
        append_raw_stream_in(&dir, chrono::Utc::now(), Some(14), "openai u", b"x").expect("save");
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700, "the log directory is owner-only");
        let files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(files.len(), 1);
        assert_eq!(mode(&files[0]), 0o600, "the capture is owner-only");
    }

    #[test]
    fn raw_stream_captures_are_pruned_by_retention() {
        let dir = tempfile::tempdir().expect("tempdir");
        let today = chrono::NaiveDate::from_ymd_opt(2026, 9, 25).unwrap();
        let name = |age: u64| {
            let day = today - chrono::Days::new(age);
            format!("{RAW_STREAM_FILE_PREFIX}.{}", day.format("%Y-%m-%d"))
        };
        for age in [1, 14, 15, 40] {
            std::fs::write(dir.path().join(name(age)), "--- end\n").unwrap();
        }

        // The log appender's prune (at start and each rollover) covers them...
        prune_old_logs(dir.path(), today, 14);
        for age in [1, 14, 15, 40] {
            assert_eq!(
                dir.path().join(name(age)).exists(),
                age <= 14,
                "{}",
                name(age)
            );
        }

        // ...and so does opening a new day's capture, with the live retention.
        let now = today.and_hms_opt(12, 0, 0).unwrap().and_utc();
        append_raw_stream_in(dir.path(), now, Some(1), "openai u", b"x").expect("save");
        assert!(dir.path().join(name(1)).exists());
        assert!(
            !dir.path().join(name(14)).exists(),
            "past the 1-day retention"
        );
        assert!(dir.path().join(name(0)).exists(), "today's capture");
    }

    #[test]
    fn build_file_layer_is_unfiltered() {
        let dir = tempfile::tempdir().expect("tempdir");
        let appender = appender_in(dir.path());
        let (writer, _guard) = tracing_appender::non_blocking(appender);
        // Just exercising the builder path — must not panic.
        let _layer = build_file_layer(writer);
    }

    #[test]
    fn daily_appender_writes_todays_file_and_appends_across_writes() {
        use std::io::Write as _;

        let dir = tempfile::tempdir().expect("tempdir");
        let mut appender = appender_in(dir.path());
        appender.write_all(b"one\n").expect("first write");
        appender.write_all(b"two\n").expect("second write");
        appender.flush().expect("flush");

        let expected = dir.path().join(format!(
            "{LOG_FILE_PREFIX}.{}",
            PrivateDailyAppender::current_day()
        ));
        assert_eq!(
            std::fs::read(&expected).expect("today's log file"),
            b"one\ntwo\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn daily_appender_creates_owner_only_log_file() {
        use std::io::Write as _;
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("tempdir");
        let mut appender = appender_in(dir.path());
        appender.write_all(b"{}\n").expect("write");

        let entries: Vec<_> = std::fs::read_dir(dir.path())
            .expect("read dir")
            .map(|entry| entry.expect("entry"))
            .collect();
        assert_eq!(entries.len(), 1, "exactly one log file");
        let mode = entries[0]
            .metadata()
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "log file must be owner-only");
    }

    #[cfg(unix)]
    #[test]
    fn log_dir_is_created_owner_only() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().expect("tempdir");
        let dir = root.path().join(".lulu").join("logs");
        secure_storage::ensure_private_dir(&dir).expect("create log dir");
        for path in [root.path().join(".lulu"), dir] {
            let mode = std::fs::metadata(&path)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o700, "{} must be owner-only", path.display());
        }
    }

    #[test]
    fn logger_filter_bad_level_falls_back() {
        let settings = LoggerSettings {
            enabled: Some(true),
            level: Some("!!!not-a-level!!!".into()),
            ..Default::default()
        };
        // An invalid directive must fall back rather than panic.
        let _filter = logger_filter(&settings);
    }

    /// How many events `settings`' filter lets through of one rmcp worker
    /// `ERROR` and one other `ERROR`.
    fn lines_logged_under(settings: &LoggerSettings) -> (usize, usize) {
        #[derive(Clone, Default)]
        struct Count(Arc<Mutex<Vec<String>>>);
        impl<S: tracing::Subscriber> Layer<S> for Count {
            fn on_event(
                &self,
                event: &tracing::Event<'_>,
                _: tracing_subscriber::layer::Context<'_, S>,
            ) {
                self.0
                    .lock()
                    .unwrap()
                    .push(event.metadata().target().to_string());
            }
        }
        let count = Count::default();
        let subscriber =
            Registry::default().with(count.clone().with_filter(logger_filter(settings)));
        tracing::subscriber::with_default(subscriber, || {
            tracing::error!(target: "rmcp::transport::worker", "worker quit with fatal");
            tracing::error!(target: "lulu::elsewhere", "another error");
        });
        let seen = count.0.lock().unwrap();
        (
            seen.iter()
                .filter(|t| *t == "rmcp::transport::worker")
                .count(),
            seen.iter().filter(|t| *t == "lulu::elsewhere").count(),
        )
    }

    fn logger_at(level: &str) -> LoggerSettings {
        LoggerSettings {
            enabled: Some(true),
            level: Some(level.into()),
            ..Default::default()
        }
    }

    /// rmcp's own `ERROR` for a server nothing listens on stays out of the
    /// log at every level, while the rest of the log is unchanged; `capability-mcp`
    /// says it once. A level that names rmcp asks for it back.
    #[test]
    fn the_rmcp_worker_error_is_kept_out_of_the_log_unless_asked_for() {
        for level in ["info", "trace", "debug,hyper=off"] {
            assert_eq!(lines_logged_under(&logger_at(level)), (0, 1), "{level}");
        }
        // A level that does not parse falls back, still without the worker.
        assert_eq!(lines_logged_under(&logger_at("!!!")), (0, 1));
        assert_eq!(
            lines_logged_under(&logger_at("info,rmcp=error")),
            (1, 1),
            "named by the user"
        );
    }

    /// What `settings`' filter lets through of a `TRACE` and a `WARN` event of
    /// each of `targets`: `(traces, warns)`.
    fn events_logged_under(
        settings: &LoggerSettings,
        targets: [&'static str; 2],
    ) -> (usize, usize) {
        #[derive(Clone, Default)]
        struct Count(Arc<Mutex<Vec<(String, tracing::Level)>>>);
        impl<S: tracing::Subscriber> Layer<S> for Count {
            fn on_event(
                &self,
                event: &tracing::Event<'_>,
                _: tracing_subscriber::layer::Context<'_, S>,
            ) {
                let meta = event.metadata();
                self.0
                    .lock()
                    .unwrap()
                    .push((meta.target().to_string(), *meta.level()));
            }
        }
        let count = Count::default();
        let subscriber =
            Registry::default().with(count.clone().with_filter(logger_filter(settings)));
        tracing::subscriber::with_default(subscriber, || {
            tracing::trace!(target: "hyper_util::client::legacy::pool", "checkout");
            tracing::warn!(target: "hyper_util::client::legacy::pool", "stale");
            tracing::trace!(target: "ignore::walk", "visit");
            tracing::trace!(target: "lulu::search", "ours");
        });
        let seen = count.0.lock().unwrap();
        let of = |prefixes: &[&str], level: tracing::Level| {
            seen.iter()
                .filter(|(target, l)| *l == level && prefixes.iter().any(|p| target.starts_with(p)))
                .count()
        };
        (
            of(&targets, tracing::Level::TRACE),
            of(&targets, tracing::Level::WARN),
        )
    }

    /// A bare `debug` or `trace` reaches every crate; the HTTP stack and the
    /// file walker stay at `warn` under it, and lulu's own detail stays. A
    /// level that names a target is the user's own filter and is left alone.
    #[test]
    fn a_verbose_level_holds_noisy_dependencies_at_warn_unless_a_target_is_named() {
        let deps = ["hyper_util", "ignore"];
        for level in ["trace", "debug", "TRACE"] {
            let settings = logger_at(level);
            assert_eq!(events_logged_under(&settings, deps), (0, 1), "{level}");
            let own = events_logged_under(&settings, ["lulu::search", "lulu::search"]).0;
            assert_eq!(
                own,
                usize::from(level.eq_ignore_ascii_case("trace")),
                "{level}"
            );
        }
        // The user names a target: nothing is added.
        assert_eq!(
            events_logged_under(&logger_at("trace,lulu=trace"), deps),
            (2, 1)
        );
        assert_eq!(
            events_logged_under(&logger_at("debug,hyper_util=trace"), deps),
            (1, 1)
        );
        // `info` never let a dependency's trace through.
        assert_eq!(events_logged_under(&logger_at("info"), deps), (0, 1));
    }

    #[test]
    fn reloading_inner_layer_keeps_filter_registered() {
        let initial: BoxLayer = Box::new(Identity::new());
        let replacement: BoxLayer = Box::new(Identity::new());
        let (reloadable, handle) = reload::Layer::new(initial);
        let filtered = reloadable.with_filter(EnvFilter::new("info"));
        let subscriber = Registry::default().with(filtered);

        tracing::subscriber::with_default(subscriber, || {
            handle.reload(replacement).expect("reload inner layer");
            tracing::info!("event after reload should not panic");
        });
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

    #[test]
    fn build_otel_layer_enabled_builds_provider() {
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

    /// An exporter that cannot be built leaves the run without export and
    /// says why (#776): it never fails the run. An endpoint that is not a URI
    /// stands in for a machine with no certificate store, which fails the
    /// same build.
    #[test]
    fn an_exporter_that_cannot_be_built_turns_export_off() {
        let settings = TelemetrySettings {
            enabled: Some(true),
            endpoint: Some("http://not a host/v1/traces".into()),
            experiment_id: Some("0".into()),
            capture_payloads: Some(false),
        };
        assert!(build_otel_layer(&settings).is_err(), "the build fails");
        let (_layer, provider, error) = otel_layer_or_off(&settings);
        assert!(provider.is_none(), "no export this run");
        let error = error.expect("the reason is kept");
        assert!(error.contains("building OTLP span exporter"), "{error}");
        let notice = export_off_notice(&error);
        assert!(
            notice.starts_with("Telemetry export is off for this run ("),
            "{notice}"
        );
        assert!(
            notice.ends_with("The log file is still written."),
            "{notice}"
        );

        // Export that builds, or is not configured, says nothing.
        let (_layer, _provider, error) = otel_layer_or_off(&TelemetrySettings::default());
        assert!(error.is_none());
    }

    #[test]
    fn apply_helpers_are_safe_before_init() {
        // Calling the live-reload helpers before init() must be a quiet
        // no-op, not a panic.
        apply_logger(&LoggerSettings::default());
        apply_telemetry(&TelemetrySettings::default());
    }
}
