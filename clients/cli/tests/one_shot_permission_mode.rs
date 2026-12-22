//! `lulu -1 --permission-mode` end to end: the flag, not the
//! configured mode, gates the run's tool calls.
//!
//! The real binary runs one-shot against a loopback fake whose tool call is
//! `bash` running `touch marker`, with a throwaway `HOME` whose config says
//! `bypass`. Without the flag the command runs, so the setup really can
//! write; with `--permission-mode manual` one-shot denies the call, the
//! file never appears and the model is told the call was denied.

#![expect(
    clippy::expect_used,
    reason = "test setup and I/O helpers: a failed step should fail the test loudly"
)]

mod common;

use std::path::Path;
use std::time::Duration;

use common::fake_openai::{home_for, FakeOpenAi};
use serde_json::Value;

/// Longest one run may take before it counts as hung.
const DEADLINE: Duration = Duration::from_mins(1);

/// Run `lulu` one-shot in `workspace` with `home`'s config, adding `flags`.
async fn one_shot(home: &Path, workspace: &Path, flags: &[&str]) -> std::process::Output {
    let run = tokio::process::Command::new(env!("CARGO_BIN_EXE_lulu"))
        .args(flags)
        .args(["-1", "make the marker"])
        .envs(common::home_env(home))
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

/// The content of every tool result the fake was sent.
fn tool_results(requests: &[Value]) -> Vec<String> {
    requests
        .iter()
        .filter_map(|request| request["messages"].as_array())
        .flatten()
        .filter(|message| message["role"] == "tool")
        .map(|message| message["content"].to_string())
        .collect()
}

#[tokio::test]
async fn permission_mode_default_blocks_a_write_the_configured_bypass_would_run() {
    let fake = FakeOpenAi::start("touch marker").await;
    let home = home_for(&fake.base_url, "bypass");

    // Control: with the configured `bypass`, the command runs.
    let control = tempfile::tempdir().expect("a control workspace");
    let output = one_shot(home.path(), control.path(), &[]).await;
    assert!(
        control.path().join("marker").exists(),
        "bypass must run the command, or this test proves nothing; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let requests_before = fake.requests().len();

    // The flag overrides it for this run: the call is denied.
    let guarded = tempfile::tempdir().expect("a guarded workspace");
    let output = one_shot(
        home.path(),
        guarded.path(),
        &["--permission-mode", "manual"],
    )
    .await;
    assert!(
        !guarded.path().join("marker").exists(),
        "--permission-mode manual must stop the write; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let guarded_requests = fake.requests().split_off(requests_before);
    let results = tool_results(&guarded_requests);
    assert!(
        results.iter().any(|result| result.contains("denied")),
        "the model must be told the call was denied: {results:?}"
    );

    // The flag changes this run only: the configured default is untouched.
    let config =
        std::fs::read_to_string(home.path().join(".lulu/config.yaml")).expect("read the config");
    assert!(config.contains("mode: bypass"), "{config}");
}

/// Every `events.jsonl` under `dir`, read whole.
fn journals(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(journals(&path));
        } else if path.file_name().is_some_and(|name| name == "events.jsonl") {
            found.push(std::fs::read_to_string(&path).expect("read a journal"));
        }
    }
    found
}

/// In `auto` a one-shot run has nobody to ask, so a `python3 -c` line the
/// guard cannot read whole is denied. The model is told so truthfully (no
/// "user denied"), is told to write the code to a file with `write` and run
/// that file, and reads the guard's finding; the journal keeps the same
/// finding, so a reader of the run's folder can name the rule.
#[tokio::test]
async fn one_shot_inline_code_is_denied_with_the_way_through_and_the_finding() {
    let fake = FakeOpenAi::start("python3 -c \"import requests; requests.get('x')\"").await;
    let home = home_for(&fake.base_url, "bypass");
    let workspace = tempfile::tempdir().expect("a workspace");

    let output = one_shot(
        home.path(),
        workspace.path(),
        &["--permission-mode", "auto"],
    )
    .await;

    let results = tool_results(&fake.requests());
    let denied = results
        .iter()
        .find(|result| result.contains("denied"))
        .unwrap_or_else(|| {
            panic!(
                "the call must be denied: {results:?}; stderr: {}",
                String::from_utf8_lossy(&output.stderr)
            )
        });
    assert!(!denied.contains("user denied"), "{denied}");
    assert!(denied.contains("this run has nobody to ask"), "{denied}");
    assert!(
        denied.contains(
            "write it to a file with the write tool, then run the file (`python3 solve.py`)"
        ),
        "{denied}"
    );
    assert!(
        denied.contains("runs code the guard does not read"),
        "the finding: {denied}"
    );

    let journals = journals(workspace.path());
    assert!(
        journals
            .iter()
            .any(|journal| journal.contains(r#""rule":"unknown""#)
                && journal.contains("requests.get('x')")),
        "the journal keeps the finding: {journals:?}"
    );
}
