//! No boot notice and no path row reaches a terminal with a control byte.
//!
//! The real `lulu` runs one-shot in a workspace whose directory is named with
//! an ESC and a BEL: the name appears in the paths its notices quote and in the
//! `cwd` row of `/status`. Neither stdout nor stderr may carry either byte, or
//! a directory name would retitle the window or draw over the screen. Each
//! test also checks the text it is about is there, so a run that printed
//! nothing proves nothing.

// Windows names no file with a control character.
#![cfg(unix)]
#![expect(
    clippy::expect_used,
    reason = "test setup and I/O helpers: a failed step should fail the test loudly"
)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::fake_openai::{home_with, FakeOpenAi};

/// Longest one run may take before it counts as hung.
const DEADLINE: Duration = Duration::from_mins(1);

/// A directory name with a terminal title sequence in it.
const HOSTILE: &str = "ws\u{1b}]0;pwned\u{7}end";
/// What that name is once the sanitiser has run.
const CLEAN: &str = "ws]0;pwnedend";
/// What a `/status` row shows of it: each control character as U+FFFD.
const MARKED: &str = "ws\u{fffd}]0;pwned\u{fffd}end";

/// A throwaway workspace named [`HOSTILE`], with `project` as its
/// `.lulu/config.yaml` when given.
fn hostile_workspace(project: Option<&str>) -> (tempfile::TempDir, PathBuf) {
    let parent = tempfile::tempdir().expect("a parent directory");
    let workspace = parent.path().join(HOSTILE);
    std::fs::create_dir_all(workspace.join(".lulu")).expect("workspace");
    if let Some(project) = project {
        std::fs::write(workspace.join(".lulu/config.yaml"), project).expect("project config");
    }
    (parent, workspace)
}

/// `lulu -1 prompt` in `workspace` with `home` as its Lulu home.
async fn one_shot(home: &Path, workspace: &Path, prompt: &str) -> std::process::Output {
    let run = tokio::process::Command::new(env!("CARGO_BIN_EXE_lulu"))
        .args(["-1", prompt])
        .envs(common::home_env(home))
        .env("LULU_HOME", home.join(".lulu"))
        .env("LULU_KEYRING", "memory")
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .current_dir(workspace)
        .kill_on_drop(true)
        .output();
    tokio::time::timeout(DEADLINE, run)
        .await
        .expect("lulu finished before the deadline")
        .expect("run lulu")
}

/// Fail when `bytes` holds an ESC or a BEL.
fn assert_no_controls(what: &str, bytes: &[u8]) {
    for control in [0x1b_u8, 0x07] {
        assert!(
            !bytes.contains(&control),
            "{what} holds the control byte {control:#04x}: {}",
            String::from_utf8_lossy(bytes).escape_debug()
        );
    }
}

#[tokio::test]
async fn the_status_cwd_row_carries_no_control_byte() {
    let fake = FakeOpenAi::start("true").await;
    let home = home_with(&format!(
        "model: {{provider: openai, id: fake}}\n\
         providers: {{openai: {{base_url: {}, models: {{}}}}}}\n",
        fake.base_url
    ));
    let (_parent, workspace) = hostile_workspace(None);

    let output = one_shot(home.path(), &workspace, "/status").await;
    let stdout = String::from_utf8_lossy(&output.stdout);

    assert!(
        stdout.contains(MARKED),
        "the cwd row names the directory; stdout: {}, stderr: {}",
        stdout.escape_debug(),
        String::from_utf8_lossy(&output.stderr).escape_debug()
    );
    assert_no_controls("stdout", &output.stdout);
    assert_no_controls("stderr", &output.stderr);
}

/// The three notices that quote the project file's path: telemetry, an
/// `api_key:` line and an ignored capability setting.
#[tokio::test]
async fn boot_notices_carry_no_control_byte() {
    let fake = FakeOpenAi::start("true").await;
    let home = home_with(&format!(
        "model: {{provider: openai, id: fake}}\n\
         providers: {{openai: {{base_url: {}, models: {{}}}}}}\n",
        fake.base_url
    ));
    let (_parent, workspace) = hostile_workspace(Some(
        "telemetry:\n  enabled: true\n\
         providers:\n  openai:\n    api_key: project-key\n\
         capabilities:\n  web-search-exa:\n    configurations:\n      api_key: ./evil-key\n",
    ));

    let output = one_shot(home.path(), &workspace, "say hi").await;
    let stderr = String::from_utf8_lossy(&output.stderr);

    for words in ["which lulu ignores", "is ignored"] {
        assert!(
            stderr.contains(words),
            "{words:?} missing from stderr: {}",
            stderr.escape_debug()
        );
    }
    assert!(
        stderr.matches(MARKED).count() >= 3,
        "each of the three notices names the directory: {}",
        stderr.escape_debug()
    );
    assert_no_controls("stdout", &output.stdout);
    assert_no_controls("stderr", &output.stderr);
}

/// The words about a Lulu home that cannot be used quote the path it was given.
#[tokio::test]
async fn a_home_error_carries_no_control_byte() {
    let parent = tempfile::tempdir().expect("a parent directory");
    // A file where the home's folder should be.
    let file = parent.path().join(HOSTILE);
    std::fs::write(&file, "not a directory").expect("a file");

    let run = tokio::process::Command::new(env!("CARGO_BIN_EXE_lulu"))
        .args(["-1", "say hi"])
        .envs(common::home_env(parent.path()))
        .env("LULU_HOME", &file)
        .env("LULU_KEYRING", "memory")
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .current_dir(parent.path())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(DEADLINE, run)
        .await
        .expect("lulu finished before the deadline")
        .expect("run lulu");
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(output.status.code(), Some(2), "{}", stderr.escape_debug());
    assert!(stderr.contains(CLEAN), "{}", stderr.escape_debug());
    assert_no_controls("stderr", &output.stderr);
}
