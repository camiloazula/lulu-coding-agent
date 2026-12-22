//! Starting the agent: the key store honoured, and what the start says of skipped projects.

use std::path::Path;

use agent::config::KeysInForce;

use super::*;

/// The saved setting of a config file holding `text`, read as boot reads it.
fn saved_in(text: &str) -> agent::config::SavedKeyStore {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    std::fs::write(&path, text).unwrap();
    agent::config::saved_key_store(&path)
}

/// The window keeps the user's choice of where keys are kept: `env` leaves
/// the OS keyring unconstructed, also when the file does not load as a
/// whole (a provider with no protocol), and an unreadable file fails closed
/// to the environment with a notice. `LULU_KEYRING` still wins.
#[test]
fn the_app_honours_key_store() {
    let env = key_source_with(None, &saved_in("key_store: env\n"));
    assert_eq!(env.in_force(), KeysInForce::Env { by_variable: false });
    assert!(env.store.keyring_service().is_none());
    assert!(env.warnings().is_empty());

    let default = key_source_with(None, &saved_in("model: a:b\n"));
    assert_eq!(default.in_force(), KeysInForce::Keyring);
    assert!(default.store.keyring_service().is_some());

    let no_protocol = "key_store: env\nproviders:\n  Mine:\n    base_url: http://localhost:1\n";
    let kept = key_source_with(None, &saved_in(no_protocol));
    assert_eq!(kept.in_force(), KeysInForce::Env { by_variable: false });
    assert!(kept.store.keyring_service().is_none());

    let unreadable = key_source_with(None, &saved_in("key_store: [env\n"));
    assert_eq!(
        unreadable.in_force(),
        KeysInForce::Env { by_variable: false }
    );
    assert!(unreadable.store.keyring_service().is_none());
    assert_eq!(unreadable.warnings().len(), 1);

    let typo = key_source_with(None, &saved_in("key_store: envv\n"));
    assert_eq!(typo.in_force(), KeysInForce::Keyring);
    assert_eq!(typo.warnings().len(), 1);

    let forced = key_source_with(Some("KEYRING"), &saved_in("key_store: env\n"));
    assert_eq!(forced.in_force(), KeysInForce::Keyring);
}

/// The start's facts for `folder`, with `global_cfg` as the user's config and
/// no key notices.
fn facts(folder: &Path, global_cfg: Config, export_notice: Option<&str>) -> StartFacts {
    StartFacts {
        folder: folder.to_path_buf(),
        merged: global_cfg.clone(),
        global: global_cfg,
        key_notices: Vec::new(),
        machine_notices: Vec::new(),
        export_notice: export_notice.map(str::to_string),
    }
}

/// A folder at `name` under `parent` holding `.lulu/config.yaml` with
/// `text`.
fn project_folder(parent: &Path, name: &str, text: &str) -> PathBuf {
    let folder = parent.join(name);
    std::fs::create_dir_all(folder.join(".lulu")).unwrap();
    std::fs::write(folder.join(".lulu/config.yaml"), text).unwrap();
    folder
}

/// A folder by an absolute path, which a project's folder must be: `/work`
/// alone names no drive on Windows.
fn work(name: &str) -> PathBuf {
    Path::new(if cfg!(windows) { r"C:\work" } else { "/work" }).join(name)
}

/// A config whose second project has no name, which the SDK skips.
fn skipping_a_project() -> Config {
    Config {
        projects: vec![
            agent::config::ProjectConfig {
                name: "lulu".to_string(),
                folders: vec![work("lulu")],
                guides: None,
            },
            agent::config::ProjectConfig {
                name: String::new(),
                folders: vec![work("guards")],
                guides: None,
            },
        ],
        ..Config::default()
    }
}

/// A project the SDK skips is said once at the start, in its words; a
/// config with none says nothing.
#[test]
fn the_start_says_each_skipped_project_once() {
    let empty = tempfile::tempdir().unwrap();
    assert!(start_notices(facts(empty.path(), Config::default(), None)).is_empty());
    assert_eq!(
        start_notices(facts(empty.path(), skipping_a_project(), None)),
        ["Project number 2 in your config is skipped: it has no name."]
    );
}

/// A notice that names a project's folder whose name holds a bidi
/// override or a zero-width space does not show them: they would reorder
/// or hide what it says. What the sanitiser puts in their place is its
/// own rule, not pinned here.
#[test]
fn a_notice_names_a_folder_without_its_bidi_or_zero_width_characters() {
    let empty = tempfile::tempdir().unwrap();
    let global = Config {
        projects: vec![agent::config::ProjectConfig {
            name: "lulu".to_string(),
            folders: vec![PathBuf::from("evil\u{202E}txt.\u{200B}sh")],
            guides: None,
        }],
        ..Config::default()
    };
    let notices = start_notices(facts(empty.path(), global, None));
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(
        notices[0].starts_with("Project \"lulu\" in your config is skipped: evil"),
        "{notices:?}"
    );
    assert!(
        !notices[0].contains(['\u{202E}', '\u{200B}']),
        "{notices:?}"
    );
}

/// Telemetry that cannot export is said after the projects the SDK
/// skips, as the TUI says it.
#[test]
fn the_export_notice_comes_after_the_skipped_projects() {
    let empty = tempfile::tempdir().unwrap();
    assert_eq!(
        start_notices(facts(
            empty.path(),
            skipping_a_project(),
            Some("Telemetry export is off.")
        )),
        [
            "Project number 2 in your config is skipped: it has no name.",
            "Telemetry export is off."
        ]
    );
}

/// A project file that is YAML but not a valid config still names the
/// settings it ignores.
#[test]
fn a_project_file_that_is_not_a_config_still_names_what_it_ignores() {
    let parent = tempfile::tempdir().unwrap();
    let folder = project_folder(
        parent.path(),
        "work",
        "model: [not, a, model]\ncapabilities: {io-local: {configurations: {sandbox: false}}}\n",
    );
    let notices = start_notices(facts(&folder, Config::default(), None));
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(
        notices[0].contains("sets capabilities.io-local.sandbox"),
        "{notices:?}"
    );
}
