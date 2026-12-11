//! `lulu -1` in a defined project (`docs/design/projects.md`), end to end.
//!
//! The real binary runs one-shot against a loopback fake model whose tool
//! call reads a file in the project's other source, with a throwaway `HOME`
//! whose config holds the project. The read returns the file's text, and an
//! entry lulu cannot use is said once on stderr, never in the answer.
//! `acp_stdio.rs` drives the same through `lulu acp`.

#![expect(
    clippy::expect_used,
    reason = "test setup and I/O helpers: a failed step should fail the test loudly"
)]

mod common;

use std::path::Path;
use std::time::Duration;

use common::fake_openai::{home_for, FakeOpenAi, ANSWER};
use serde_json::{json, Value};

/// Longest one run may take before it counts as hung.
const DEADLINE: Duration = Duration::from_mins(1);

/// Run `lulu -1` in `workspace` with `home`'s config.
async fn one_shot(home: &Path, workspace: &Path) -> std::process::Output {
    let run = tokio::process::Command::new(env!("CARGO_BIN_EXE_lulu"))
        .args(["-1", "read the notes"])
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

/// Append `projects` (YAML) to `home`'s config.
fn add_projects(home: &Path, projects: &str) {
    let config = home.join(".lulu/config.yaml");
    let mut text = std::fs::read_to_string(&config).expect("the home's config");
    text.push_str(projects);
    std::fs::write(&config, text).expect("write the projects");
}

/// The text of every tool result the fake was sent.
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
async fn a_one_shot_in_a_projects_primary_reads_its_other_source_and_names_a_skipped_entry() {
    let source = tempfile::tempdir().expect("a source folder");
    let notes = source.path().join("notes.txt");
    std::fs::write(&notes, "the-other-source-marker\n").expect("write the source's file");
    let fake =
        FakeOpenAi::start_calling("read", &json!({"path": notes.display().to_string()})).await;
    let home = home_for(&fake.base_url, "manual");
    let workspace = tempfile::tempdir().expect("a primary folder");
    add_projects(
        home.path(),
        &format!(
            "projects:\n  - name: lulu\n    folders:\n      - {}\n      - {}\n  \
             - name: empty\n    folders: []\n",
            workspace.path().display(),
            source.path().display()
        ),
    );

    let output = one_shot(home.path(), workspace.path()).await;
    let (stdout, stderr) = (
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(output.status.success(), "{stderr}");
    let results = tool_results(&fake.requests());
    assert!(
        results
            .first()
            .is_some_and(|read| read.contains("the-other-source-marker")),
        "{results:?}"
    );
    assert!(stdout.contains(ANSWER), "{stdout}");
    let notice = "Project \"empty\" in your config is skipped: it has no folders.";
    assert_eq!(stderr.matches(notice).count(), 1, "{stderr}");
    assert!(!stdout.contains("is skipped"), "{stdout}");
}
