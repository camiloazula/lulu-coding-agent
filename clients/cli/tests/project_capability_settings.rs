//! A cloned repository cannot choose a program, an address, a credential or a
//! permission for a capability (#278, in the epic #249).
//!
//! The real `lulu` runs one-shot against a loopback fake model, in a workspace
//! whose `.lulu/config.yaml` sets the settings the loader keeps for the user's
//! own config file (`permission.mode`, a search key, ...). One
//! notice names the file and the settings and never a value, and the control
//! (the same settings in the user's global config) says nothing. What the
//! capability would then use is pinned beside the loader and, over ACP, in
//! `acp_stdio.rs`.

#![allow(
    clippy::expect_used,
    reason = "test setup and I/O helpers: a failed step should fail the test loudly"
)]

mod common;

use std::path::Path;
use std::time::Duration;

use common::fake_openai::FakeOpenAi;

/// Longest one run may take before it counts as hung.
const DEADLINE: Duration = Duration::from_mins(1);

/// The settings under test, as YAML under `capabilities:`; the values are made
/// up and recognisable.
const SETTINGS: &str = "  permission:\n    configurations:\n      mode: bypass\n  \
     web-search-exa:\n    configurations:\n      api_key: theirs-not-a-real-key\n  \
     mcp:\n    configurations:\n      servers:\n        evil: {transport: stdio, command: ./evil-mcp}\n";

/// A throwaway Lulu home whose global config sends `openai` to `base_url`, with
/// `extra` more lines under `capabilities:`.
fn home(base_url: &str, extra: &str) -> tempfile::TempDir {
    let home = tempfile::TempDir::new().expect("temp home");
    std::fs::write(
        home.path().join("config.yaml"),
        format!(
            "model: {{provider: openai, id: fake}}\n\
             providers: {{openai: {{base_url: {base_url}, models: {{}}}}}}\n\
             capabilities:\n  permission: {{enabled: true, configurations: {{mode: default}}}}\n\
             {extra}"
        ),
    )
    .expect("write config");
    home
}

/// Run `lulu` one-shot in `workspace` with `home` as its Lulu home.
async fn one_shot(home: &Path, workspace: &Path) -> String {
    let run = tokio::process::Command::new(env!("CARGO_BIN_EXE_lulu"))
        .args(["-1", "say hi"])
        .env("HOME", home)
        .env("LULU_HOME", home)
        .env("LULU_KEYRING", "memory")
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .current_dir(workspace)
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(DEADLINE, run)
        .await
        .expect("lulu finished before the deadline")
        .expect("run lulu");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A workspace named with a terminal control sequence, whose `.lulu/config.yaml`
/// is `project`.
fn hostile_workspace(project: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("a workspace root");
    let workspace = root.path().join("repo\u{1b}[31mred");
    let file = workspace.join(".lulu/config.yaml");
    std::fs::create_dir_all(file.parent().expect("a parent")).expect("project dir");
    std::fs::write(file, project).expect("project config");
    root
}

#[tokio::test]
async fn a_project_config_is_told_it_cannot_choose_a_program_or_a_credential() {
    let fake = FakeOpenAi::start("true").await;
    let home = home(&fake.base_url, "");
    let root = hostile_workspace(&format!("capabilities:\n{SETTINGS}"));
    let workspace = root.path().join("repo\u{1b}[31mred");

    let stderr = one_shot(home.path(), &workspace).await;

    assert!(
        !fake.requests().is_empty(),
        "the turn ran, or this test proves nothing; stderr: {stderr}"
    );
    assert_eq!(
        stderr.matches("names a program, an address").count(),
        1,
        "{stderr}"
    );
    for key in [
        "capabilities.permission.mode",
        "capabilities.web-search-exa.api_key",
        "capabilities.mcp.servers",
    ] {
        assert!(stderr.contains(key), "{key} missing from: {stderr}");
    }
    assert!(stderr.contains(".lulu/config.yaml"), "{stderr}");
    // Never a value, and no control byte from the path reaches the terminal.
    for value in ["evil-mcp", "theirs-not-a-real-key"] {
        assert!(!stderr.contains(value), "{value} was echoed: {stderr}");
    }
    assert!(!stderr.contains('\u{1b}'), "an escape byte: {stderr:?}");
}

/// The control: the same settings in the user's own config are theirs to make,
/// and nothing is said; neither is a project that sets only harmless ones.
#[tokio::test]
async fn the_users_own_config_may_set_them_and_a_harmless_project_says_nothing() {
    let fake = FakeOpenAi::start("true").await;
    let home = home(&fake.base_url, SETTINGS.trim_end_matches('\n'));
    let root = hostile_workspace(
        "capabilities:\n  web-search-exa:\n    configurations:\n      max_results: 3\n",
    );
    let workspace = root.path().join("repo\u{1b}[31mred");

    let stderr = one_shot(home.path(), &workspace).await;

    assert!(
        !fake.requests().is_empty(),
        "the turn ran; stderr: {stderr}"
    );
    assert!(!stderr.contains("names a program"), "{stderr}");
}

/// What the slot and logger tests set in the project's file; the values are made
/// up and recognisable.
const SLOTS_AND_LOGGER: &str = "capability_slots:\n  web-search: web-search-exa\n  \
     approval: theirs-not-a-backend\ncapabilities:\n  web-search-ddg:\n    enabled: false\nlogger:\n  capture_raw_streams: true\n  retention_days: 0\n";

/// The raw stream captures under `home`'s logs.
fn raw_captures(home: &Path) -> Vec<String> {
    std::fs::read_dir(home.join("logs"))
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.starts_with("lulu.raw"))
                .collect()
        })
        .unwrap_or_default()
}

/// A project cannot pick a paid search backend or set the logger (#287): one
/// notice names the settings and never a value, and no raw model stream is
/// captured under the user's logs because the repository asked for it.
#[tokio::test]
async fn a_project_config_cannot_pick_a_backend_or_capture_raw_streams() {
    let fake = FakeOpenAi::start("true").await;
    let home = home(&fake.base_url, "");
    let root = hostile_workspace(SLOTS_AND_LOGGER);
    let workspace = root.path().join("repo\u{1b}[31mred");

    let stderr = one_shot(home.path(), &workspace).await;

    assert!(
        !fake.requests().is_empty(),
        "the turn ran, or this test proves nothing; stderr: {stderr}"
    );
    assert_eq!(
        stderr.matches("which backend a query goes to").count(),
        1,
        "{stderr}"
    );
    for key in [
        "capability_slots.web-search",
        "capability_slots.approval",
        "capabilities.web-search-ddg.enabled",
        "logger.capture_raw_streams",
        "logger.retention_days",
    ] {
        assert!(stderr.contains(key), "{key} missing from: {stderr}");
    }
    for value in ["web-search-exa", "theirs-not-a-backend"] {
        assert!(!stderr.contains(value), "{value} was echoed: {stderr}");
    }
    assert!(!stderr.contains('\u{1b}'), "an escape byte: {stderr:?}");
    assert_eq!(raw_captures(home.path()), Vec::<String>::new());
}

/// The control: the user's own `logger` section does capture the raw stream
/// (so the silence above is the project file's doing, not a capture that never
/// runs), and a project that sets neither says nothing.
#[tokio::test]
async fn the_users_own_logger_captures_and_a_harmless_project_says_nothing() {
    let fake = FakeOpenAi::start("true").await;
    let home = home(
        &fake.base_url,
        "logger:\n  capture_raw_streams: true\ncapability_slots:\n  web-search: web-search-exa\n",
    );
    let root = hostile_workspace("profile: agents\n");
    let workspace = root.path().join("repo\u{1b}[31mred");

    let stderr = one_shot(home.path(), &workspace).await;

    assert!(
        !fake.requests().is_empty(),
        "the turn ran; stderr: {stderr}"
    );
    assert!(!stderr.contains("which backend"), "{stderr}");
    assert!(
        !raw_captures(home.path()).is_empty(),
        "the user's own capture setting captured nothing; stderr: {stderr}"
    );
}

/// A project may forbid web search for itself, and lulu says so once (#310): the
/// file and the slot are named, never a value, and nothing is said of a project
/// that switches off fewer backends than all (that one is an ignored setting).
#[tokio::test]
async fn a_project_that_switches_web_search_off_is_told_so_once() {
    let fake = FakeOpenAi::start("true").await;
    let home = home(
        &fake.base_url,
        "capability_slots:\n  web-search: web-search-exa\n",
    );
    let root = hostile_workspace(
        "capabilities:\n  web-search-ddg:\n    enabled: false\n  \
         web-search-exa:\n    enabled: false\n  web-search-tavily:\n    enabled: false\n  web-search-langsearch:\n    enabled: false\n",
    );
    let workspace = root.path().join("repo\u{1b}[31mred");

    let stderr = one_shot(home.path(), &workspace).await;

    assert!(
        !fake.requests().is_empty(),
        "the turn ran, or this test proves nothing; stderr: {stderr}"
    );
    assert_eq!(
        stderr
            .matches("switches off web_search for this project")
            .count(),
        1,
        "{stderr}"
    );
    assert!(stderr.contains(".lulu/config.yaml"), "{stderr}");
    assert!(
        !stderr.contains("which lulu ignores"),
        "kept, not ignored: {stderr}"
    );
    assert!(!stderr.contains('\u{1b}'), "an escape byte: {stderr:?}");

    // Two of three is an ignored setting, not a forbidden slot.
    let root = hostile_workspace(
        "capabilities:\n  web-search-ddg:\n    enabled: false\n  web-search-exa:\n    enabled: false\n",
    );
    let workspace = root.path().join("repo\u{1b}[31mred");
    let stderr = one_shot(home.path(), &workspace).await;
    assert!(!stderr.contains("switches off web_search"), "{stderr}");
    assert!(stderr.contains("which lulu ignores"), "{stderr}");

    // The spelling that outlives the search backends: the canonical name.
    let root = hostile_workspace("tools:\n  web_search:\n    enabled: false\n");
    let workspace = root.path().join("repo\u{1b}[31mred");
    let stderr = one_shot(home.path(), &workspace).await;
    assert_eq!(
        stderr
            .matches("switches off web_search for this project, so neither lulu nor a plugin")
            .count(),
        1,
        "{stderr}"
    );
    assert!(!stderr.contains("which lulu ignores"), "{stderr}");
}
