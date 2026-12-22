use std::path::Path;

use config::ProjectConfig;

use super::*;

/// A folder holding `.lulu/config.yaml` with `text`.
fn folder_with(text: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp folder");
    std::fs::create_dir_all(dir.path().join(".lulu")).expect("the .lulu folder");
    std::fs::write(dir.path().join(".lulu/config.yaml"), text).expect("the project config");
    dir
}

/// The file a notice names, as notices name it.
fn file_words(folder: &Path) -> String {
    path_text(&folder.join(".lulu").join("config.yaml"))
}

/// A global config with one entry of `projects:` the SDK cannot use.
fn global_with_an_unusable_project() -> Config {
    let mut global = Config::default();
    global.projects.push(ProjectConfig {
        name: "empty".to_string(),
        folders: Vec::new(),
        guides: None,
    });
    global
}

fn facts(folder: &Path, global_cfg: Config, merged_cfg: Config) -> StartFacts {
    StartFacts {
        folder: folder.to_path_buf(),
        global: global_cfg,
        merged: merged_cfg,
        key_notices: vec!["a key notice".to_string()],
        export_notice: Some("telemetry cannot export".to_string()),
        machine_notices: Vec::new(),
    }
}

/// One notice of each kind, in the one order: the keys, the project file's
/// telemetry, settings and switched-off slot, the unusable projects, the
/// export.
#[test]
fn the_notices_come_in_the_one_order() {
    let dir = folder_with(
        "telemetry: {endpoint: 'http://example.test'}\n\
         capabilities: {io-local: {configurations: {sandbox: false}}}\n",
    );
    let global = global_with_an_unusable_project();
    let mut merged = global.clone();
    merged
        .from_project
        .project_forbidden_tools
        .insert("web_search".to_string());
    let notices = gather(facts(dir.path(), global.clone(), merged));
    let file = file_words(dir.path());

    assert_eq!(notices.len(), 6, "{notices:#?}");
    assert_eq!(notices[0], "a key notice");
    assert!(
        notices[1].starts_with(&format!(
            "{file} sets telemetry.endpoint, which lulu ignores"
        )),
        "{notices:#?}"
    );
    assert!(
        notices[2].starts_with(&format!("{file} sets capabilities.io-local.sandbox")),
        "{notices:#?}"
    );
    assert!(
        notices[3].starts_with(&format!("{file} switches off web_search")),
        "{notices:#?}"
    );
    assert_eq!(
        notices[4..5],
        crate::commands::project::unusable(&global)[..]
    );
    assert_eq!(notices[5], "telemetry cannot export");
}

#[test]
fn a_folder_with_no_project_config_says_only_the_rest() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let notices = gather(facts(dir.path(), Config::default(), Config::default()));
    assert_eq!(notices, ["a key notice", "telemetry cannot export"]);
}

/// A project file that is YAML but not a valid config still names the
/// settings it ignores, though the config loader cannot read it.
#[test]
fn a_project_file_that_is_not_a_config_still_names_what_it_ignores() {
    let dir = folder_with(
        "model: [not, a, model]\n\
         capabilities: {io-local: {configurations: {sandbox: false}}}\n",
    );
    assert!(
        config::ProjectFile::find(dir.path()).is_err(),
        "the loader refuses the file"
    );
    let notices = gather(StartFacts {
        key_notices: Vec::new(),
        export_notice: None,
        ..facts(dir.path(), Config::default(), Config::default())
    });
    assert_eq!(notices.len(), 1, "{notices:#?}");
    assert!(
        notices[0].starts_with(&format!(
            "{} sets capabilities.io-local.sandbox",
            file_words(dir.path())
        )),
        "{notices:#?}"
    );
}

/// What a terminal would obey is stripped from every notice, the ones a
/// client adds included; a line break stays.
#[test]
fn notices_come_out_clean() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let notices = gather(StartFacts {
        key_notices: vec!["a\u{202E}b\x1b]0;x\x07c".to_string()],
        export_notice: Some("no\u{200B}export".to_string()),
        ..facts(dir.path(), Config::default(), Config::default())
    });
    assert_eq!(notices, ["ab]0;xc", "noexport"]);
    assert_eq!(
        clean(["one\ntwo\tthree\u{202E}".to_string()]),
        ["one\ntwo\tthree"]
    );
}

/// A machine with no shell says how to get one, and one with no sandbox says
/// that commands run without it; after the rest.
#[test]
fn what_the_machine_cannot_do_is_said_last() {
    assert_eq!(machine_words(None, true), Vec::<String>::new());
    let words = machine_words(Some(ShellProgramError::NoGitBash), false);
    assert_eq!(words.len(), 2, "{words:?}");
    assert!(
        words[0].starts_with("Commands cannot run: ") && words[0].contains("LULU_BASH"),
        "{words:?}"
    );
    assert_eq!(words[1], crate::commands::sandbox::UNAVAILABLE);
    let dir = tempfile::tempdir().expect("a temp folder");
    let notices = gather(StartFacts {
        machine_notices: words.clone(),
        ..facts(dir.path(), Config::default(), Config::default())
    });
    assert_eq!(notices[2..], words[..]);
}
