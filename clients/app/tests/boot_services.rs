//! The app's start applies what the user saved for capture
//! (`boot.rs`, `lulu_sdk::boot::services`), as the TUI's does: a saved
//! `telemetry.capture_payloads: true` puts the prompt and completion on each
//! model call's span from the start, and a saved
//! `logger.capture_raw_streams: true` installs the raw stream sink.
//!
//! The two switches, the tracing subscriber and the Lulu home are the
//! process's, so this runs as a program of its own: it makes a temporary
//! folder the Lulu home before anything reads one, writes the user's config
//! there, and never reads the developer's own `~/.lulu`. Keys are kept in
//! memory, so the OS keyring is never reached.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::print_stdout,
    reason = "a test: a failed step fails it loudly"
)]

use std::path::Path;
use std::time::Duration;

use agent::StorageDirs;
use lulu_app::bridge::Bridge;

const LIMIT: Duration = Duration::from_mins(2);

fn main() {
    // First, as in the app's own `main` (`docs/design/sandbox.md`).
    lulu_sdk::capabilities::io::sandbox::enter();
    the_start_applies_the_saved_capture_settings();
    println!("boot_services: ok");
}

fn the_start_applies_the_saved_capture_settings() {
    let here = tempfile::tempdir().unwrap();
    let home = here.path().join("home");
    let workspace = here.path().join("work");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&workspace).unwrap();
    StorageDirs::set_lulu_home_override(&home).expect("nothing picked a Lulu home first");
    write_config(&home);
    assert!(!agent::trace_payloads_enabled(), "off before the start");
    assert!(!agent::providers::raw_stream_capture_on());

    let bridge = Bridge::new().unwrap();
    let keys = agent::boot_keys::KeySource::choose(
        Some("memory"),
        agent::config::KeyStore::Keyring,
        "lulu-coding-agent:/app-boot-services".to_string(),
    );
    let booted = bridge
        .block_on_for(LIMIT, lulu_app::boot::boot_in(keys, workspace))
        .expect("the agent starts in time, without a panic")
        .unwrap();
    let payloads = agent::trace_payloads_enabled();
    let raw = agent::providers::raw_stream_capture_on();
    let lulu_app::boot::Booted {
        fleet, telemetry, ..
    } = booted;
    bridge
        .block_on_for(LIMIT, async move { fleet.shutdown().await })
        .expect("the agents stop");
    drop(telemetry);

    assert_eq!(
        (payloads, raw),
        (true, true),
        "the saved (telemetry.capture_payloads, logger.capture_raw_streams) are applied"
    );
}

/// The user's config: a model nothing reaches, and both capture switches
/// saved on.
fn write_config(home: &Path) {
    std::fs::write(
        home.join("config.yaml"),
        "model: {provider: openai, id: fake}\n\
         providers: {openai: {base_url: 'http://127.0.0.1:9/v1', models: {}}}\n\
         telemetry: {capture_payloads: true}\n\
         logger: {capture_raw_streams: true}\n",
    )
    .unwrap();
}
