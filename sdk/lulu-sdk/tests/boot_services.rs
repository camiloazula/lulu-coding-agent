//! `lulu_sdk::boot::services` in a process of its own: the tracing
//! subscriber installs once per process, and the capture switches are
//! process-wide.

use lulu_sdk::{Config, StorageDirs};

/// With both capture settings saved, the start leaves both switches on and
/// makes the log folder.
#[test]
fn the_services_start_the_logs_and_apply_the_saved_capture() {
    let home = tempfile::tempdir().expect("a temp home");
    let storage = StorageDirs::at(home.path());
    let mut config = Config::default();
    config.telemetry.capture_payloads = Some(true);
    config.logger.capture_raw_streams = Some(true);
    assert!(!agent::trace_payloads_enabled());
    assert!(!agent::providers::raw_stream_capture_on());

    let services = lulu_sdk::boot::services(&storage, &config).expect("the services start");

    assert!(agent::trace_payloads_enabled());
    assert!(agent::providers::raw_stream_capture_on());
    assert!(storage.logs().is_dir(), "the log folder is made");
    drop(services);
}

/// A log folder that cannot be made fails the start before anything is
/// installed or applied, and reads as telemetry's failure does: `{}`, and,
/// once it is a program's `anyhow::Error`, `{:#}` and `{:?}` (without a
/// backtrace an environment may ask for).
#[test]
fn a_log_folder_that_cannot_be_made_fails_the_start_in_the_same_words() {
    let home = tempfile::tempdir().expect("a temp home");
    let blocker = home.path().join("a-file");
    std::fs::write(&blocker, "not a folder").expect("write the file");
    let storage = StorageDirs::at(&blocker);
    let logs = storage.logs();
    let cause = std::fs::create_dir_all(&logs)
        .expect_err("a folder under a file")
        .to_string();
    let Err(error) = lulu_sdk::boot::services(&storage, &Config::default()) else {
        panic!("a log folder under a file cannot be made");
    };
    let head = format!("creating log dir {}", logs.display());
    assert_eq!(format!("{error}"), head);
    let error = anyhow::Error::from(error);
    assert_eq!(format!("{error:#}"), format!("{head}: {cause}"));
    let debug = format!("{error:?}");
    let debug = debug
        .split("\n\nStack backtrace:")
        .next()
        .unwrap_or_default();
    assert_eq!(debug, format!("{head}\n\nCaused by:\n    {cause}"));
}
