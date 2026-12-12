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
