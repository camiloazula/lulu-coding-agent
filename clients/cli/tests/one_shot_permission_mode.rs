//! `lulu -1 --permission-mode` end to end (#71): the flag, not the
//! configured mode, gates the run's tool calls.
//!
//! The real binary runs one-shot against a loopback fake whose tool call is
//! `bash` running `touch marker`, with a throwaway `HOME` whose config says
//! `bypass`. Without the flag the command runs, so the setup really can
//! write; with `--permission-mode default` one-shot denies the call, the
//! file never appears and the model is told the call was denied.

#![allow(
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
        .env("HOME", home)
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
        &["--permission-mode", "default"],
    )
    .await;
    assert!(
        !guarded.path().join("marker").exists(),
        "--permission-mode default must stop the write; stderr: {}",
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
