//! The app's start does what the TUI's does before it builds an agent
//! (`boot.rs`, `lulu_sdk::boot`): it applies what the user saved for capture
//! (a saved `telemetry.capture_payloads: true` puts the prompt and
//! completion on each model call's span from the start, and a saved
//! `logger.capture_raw_streams: true` installs the raw stream sink), and it
//! writes each capability's defaults into the user's `config.yaml`, unless
//! that file still holds an `api_key:` line.
//!
//! The two switches, the tracing subscriber and the Lulu home are the
//! process's, so this runs as a program of its own, and the file that keeps
//! its `api_key:` line is checked by the same program run again with
//! `LULU_BOOT_SERVICES_HALF=kept` in its environment, in a home of its own.
//! Each run makes a temporary folder the Lulu home before anything reads one,
//! writes the user's config there, and never reads the developer's own
//! `~/.lulu`. Keys are kept in memory, so the OS keyring is never reached.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::print_stdout,
    reason = "a test: a failed step fails it loudly"
)]

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use agent::StorageDirs;
use lulu_app::bridge::Bridge;

const LIMIT: Duration = Duration::from_mins(2);

/// The user's config: a model nothing reaches, and both capture switches
/// saved on.
const CAPTURING: &str = "model: {provider: openai, id: fake}\n\
     providers: {openai: {base_url: 'http://127.0.0.1:9/v1', models: {}}}\n\
     telemetry: {capture_payloads: true}\n\
     logger: {capture_raw_streams: true}\n";

/// The same model, with an `api_key:` line the start says it ignores.
const WITH_API_KEY: &str = "model: {provider: openai, id: fake}\n\
     providers: {openai: {base_url: 'http://127.0.0.1:9/v1', api_key: sk-ignored, models: {}}}\n";

/// The variable that picks the second half, `kept`: not an argument, since
/// `cargo test -p lulu-app kept` hands this program its filter as one.
const HALF: &str = "LULU_BOOT_SERVICES_HALF";

fn main() {
    // First, as in the app's own `main` (`docs/design/sandbox.md`).
    lulu_sdk::capabilities::io::sandbox::enter();
    if std::env::var_os(HALF).is_some_and(|half| half == "kept") {
        a_file_with_an_api_key_line_is_not_rewritten();
        return;
    }
    the_start_applies_the_saved_capture_settings_and_writes_the_defaults();
    let kept = Command::new(std::env::current_exe().unwrap())
        .env(HALF, "kept")
        .status()
        .unwrap();
    assert!(kept.success(), "the run with an `api_key:` line: {kept}");
    println!("boot_services: ok");
}

fn the_start_applies_the_saved_capture_settings_and_writes_the_defaults() {
    let here = tempfile::tempdir().unwrap();
    let file = start_in(here.path(), CAPTURING, |_| ());
    assert!(!CAPTURING.contains("trust_project_skills"));
    assert!(
        file.contains("trust_project_skills"),
        "the first start writes the capabilities' defaults:\n{file}"
    );
}

fn a_file_with_an_api_key_line_is_not_rewritten() {
    let here = tempfile::tempdir().unwrap();
    let file = start_in(here.path(), WITH_API_KEY, |notices| {
        assert!(
            notices
                .iter()
                .any(|notice| notice.contains("`api_key`") && notice.contains("is ignored")),
            "the start says the line is ignored: {notices:?}"
        );
    });
    assert_eq!(file, WITH_API_KEY, "the file is left as it was");
}

/// Boot the app once with `config` as the user's file in a Lulu home under
/// `here`, check that the saved capture settings are applied, hand the
/// start's notices to `notices`, shut the fleet down, and return the user's
/// file as the start left it.
fn start_in(here: &Path, config: &str, notices: impl FnOnce(&[String])) -> String {
    let home = here.join("home");
    let workspace = here.join("work");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&workspace).unwrap();
    StorageDirs::set_lulu_home_override(&home).expect("nothing picked a Lulu home first");
    let file = home.join("config.yaml");
    std::fs::write(&file, config).unwrap();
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
    let captured = (
        agent::trace_payloads_enabled(),
        agent::providers::raw_stream_capture_on(),
    );
    notices(&booted.notices);
    let lulu_app::boot::Booted {
        fleet, telemetry, ..
    } = booted;
    bridge
        .block_on_for(LIMIT, async move { fleet.shutdown().await })
        .expect("the agents stop");
    drop(telemetry);

    let saved = config.contains("capture_payloads: true");
    assert_eq!(
        captured,
        (saved, saved),
        "the saved (telemetry.capture_payloads, logger.capture_raw_streams) are applied"
    );
    std::fs::read_to_string(&file).unwrap()
}
