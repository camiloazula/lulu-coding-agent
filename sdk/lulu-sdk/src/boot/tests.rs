use std::cell::Cell;
use std::sync::Mutex;

use agent::capabilities_core::RecoverPoisonedLock;
use agent::config::LoggerSettings;

use super::*;

/// Serialises the tests that set the process-wide capture switches.
static SWITCHES: Mutex<()> = Mutex::new(());

/// A config that saves both capture switches as `on`.
fn capturing(on: bool) -> Config {
    let mut config = Config::default();
    config.telemetry.capture_payloads = Some(on);
    config.logger.capture_raw_streams = Some(on);
    config
}

#[test]
fn applying_the_capture_settings_sets_each_switch_both_ways() {
    let _held = SWITCHES.lock().recover_poisoned();
    let (payloads, raw) = (
        agent::trace_payloads_enabled(),
        agent::providers::raw_stream_capture_on(),
    );

    apply_capture(&capturing(true));
    assert!(agent::trace_payloads_enabled());
    assert!(agent::providers::raw_stream_capture_on());
    apply_capture(&capturing(false));
    assert!(!agent::trace_payloads_enabled());
    assert!(!agent::providers::raw_stream_capture_on());
    let mut one = Config::default();
    one.telemetry.capture_payloads = Some(true);
    apply_capture(&one);
    assert!(agent::trace_payloads_enabled(), "each from its own setting");
    assert!(!agent::providers::raw_stream_capture_on());

    agent::providers::set_trace_payloads(payloads);
    agent::providers::set_raw_stream_sink(if raw {
        raw_stream_sink(&capturing(true).logger)
    } else {
        None
    });
}

#[test]
fn raw_stream_capture_is_wired_only_when_opted_in() {
    assert!(raw_stream_sink(&LoggerSettings::default()).is_none());
    let on = LoggerSettings {
        capture_raw_streams: Some(true),
        ..Default::default()
    };
    assert!(raw_stream_sink(&on).is_some());
}

/// A file the defaults are written to, in a folder of its own.
fn config_file() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("a temp folder");
    let file = dir.path().join("config.yaml");
    (dir, file)
}

fn ignored(global: bool) -> IgnoredApiKeys {
    IgnoredApiKeys {
        path: PathBuf::from("config.yaml"),
        providers: Vec::new(),
        global,
    }
}

/// The first start fills the defaults and writes them; the next adds
/// nothing, writes nothing and does not ask for the file's path.
#[test]
fn the_defaults_are_written_once() {
    let (_dir, file) = config_file();
    let registry = crate::capabilities::registry([]);
    let mut global = Config::default();
    assert!(write_capability_defaults(
        &mut global,
        &registry,
        || file.clone(),
        &[]
    ));
    assert!(!global.capabilities.is_empty());
    let written = std::fs::read_to_string(&file).expect("the defaults were written");
    for name in global.capabilities.keys() {
        assert!(written.contains(name.as_str()), "{name} in {written}");
    }

    std::fs::remove_file(&file).expect("the file goes");
    let asked = Cell::new(false);
    assert!(!write_capability_defaults(
        &mut global,
        &registry,
        || {
            asked.set(true);
            file.clone()
        },
        &[]
    ));
    assert!(!file.exists(), "nothing added, nothing written");
    assert!(!asked.get(), "no save, no path");
}

/// The user's own file still holding an `api_key:` line is not rewritten,
/// though the defaults are filled in memory, and its path is not asked for;
/// a project file's line does not hold the save back.
#[test]
fn an_api_key_line_in_the_users_file_holds_the_save_back() {
    let registry = crate::capabilities::registry([]);
    let (_dir, file) = config_file();
    let mut global = Config::default();
    let asked = Cell::new(false);
    assert!(write_capability_defaults(
        &mut global,
        &registry,
        || {
            asked.set(true);
            file.clone()
        },
        &[ignored(false), ignored(true)]
    ));
    assert!(!global.capabilities.is_empty(), "filled in memory");
    assert!(!file.exists(), "the user's file is not rewritten");
    assert!(!asked.get(), "no save, no path");

    let (_dir, file) = config_file();
    let mut global = Config::default();
    assert!(write_capability_defaults(
        &mut global,
        &registry,
        || file.clone(),
        &[ignored(false)]
    ));
    assert!(file.exists(), "a project file's line holds nothing back");
}
