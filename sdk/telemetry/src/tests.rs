//! The telemetry's tests: log files and their retention, captures, filters and export.
use super::*;
use crate::daily_appender::LOG_FILE_PREFIX;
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

/// A log folder that cannot be made fails `init` before anything is
/// installed, and reads the same three ways it is printed: `{}` (a notice),
/// and, once it is a program's `anyhow::Error`, `{:#}` (`lulu-app`'s start)
/// and `{:?}` (the cli's `main`), the last without the backtrace an
/// environment may ask for.
#[test]
fn a_log_folder_that_cannot_be_made_reads_the_same_three_ways() {
    let root = tempfile::tempdir().expect("tempdir");
    let blocker = root.path().join("a-file");
    std::fs::write(&blocker, "not a folder").expect("write the file");
    let dir = blocker.join("logs");
    let cause = std::fs::create_dir_all(&dir)
        .expect_err("a folder under a file")
        .to_string();
    let Err(error) = init(&Config::default(), &dir) else {
        panic!("a log folder under a file cannot be made");
    };
    let head = format!("creating log dir {}", dir.display());
    assert_eq!(format!("{error}"), head);
    assert_eq!(error.with_causes(), format!("{head}: {cause}"));
    let error = anyhow::Error::from(error);
    assert_eq!(format!("{error:#}"), format!("{head}: {cause}"));
    let debug = format!("{error:?}");
    let debug = debug
        .split("\n\nStack backtrace:")
        .next()
        .unwrap_or_default();
    assert_eq!(debug, format!("{head}\n\nCaused by:\n    {cause}"));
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
    let subscriber = Registry::default().with(count.clone().with_filter(logger_filter(settings)));
    tracing::subscriber::with_default(subscriber, || {
        tracing::error!(target: "rmcp::transport::worker", "worker quit with fatal");
        tracing::error!(target: "lulu::elsewhere", "another error");
    });
    let seen = count.0.lock().unwrap();
    (
        seen.iter()
            .filter(|logged_target| *logged_target == "rmcp::transport::worker")
            .count(),
        seen.iter()
            .filter(|logged_target| *logged_target == "lulu::elsewhere")
            .count(),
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
fn events_logged_under(settings: &LoggerSettings, targets: [&'static str; 2]) -> (usize, usize) {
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
    let subscriber = Registry::default().with(count.clone().with_filter(logger_filter(settings)));
    tracing::subscriber::with_default(subscriber, || {
        tracing::trace!(target: "hyper_util::client::legacy::pool", "checkout");
        tracing::warn!(target: "hyper_util::client::legacy::pool", "stale");
        tracing::trace!(target: "ignore::walk", "visit");
        tracing::trace!(target: "lulu::search", "ours");
    });
    let seen = count.0.lock().unwrap();
    let of = |prefixes: &[&str], level: tracing::Level| {
        seen.iter()
            .filter(|(target, logged_level)| {
                *logged_level == level && prefixes.iter().any(|prefix| target.starts_with(prefix))
            })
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
/// says why: it never fails the run. An endpoint that is not a URI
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

/// A thread that panicked while it held the export's provider changes
/// nothing: the guard still takes the provider out when it is dropped, with
/// no panic of its own.
#[test]
fn a_poisoned_provider_lock_is_taken_as_before() {
    std::thread::scope(|scope| {
        let holder = scope.spawn(|| {
            let _held = OTEL_PROVIDER.lock();
            std::panic::resume_unwind(Box::new("the holder fails"));
        });
        assert!(holder.join().is_err(), "the holder panicked");
    });
    assert!(OTEL_PROVIDER.is_poisoned());
    let (_writer, file_guard) = tracing_appender::non_blocking(std::io::sink());
    drop(TelemetryGuard {
        _file_guard: file_guard,
        export_notice: None,
    });
    apply_telemetry(&TelemetrySettings::default());
}
