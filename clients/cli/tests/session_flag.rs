//! `lulu --session <id>` end to end: a saved session runs in the folder it was
//! saved in, whatever folder `lulu` is started from
//! (`agent::session_folder`).
//!
//! The real binary runs one-shot against a loopback fake whose tool call reads
//! `where.txt`, a relative path: it resolves in the folder the session runs
//! in, and the two folders hold different words. A folder that is gone is
//! refused before any model call, and a session that recorded no folder runs
//! where `lulu` started, with a notice.

#![expect(
    clippy::expect_used,
    reason = "test setup and I/O helpers: a failed step should fail the test loudly"
)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::fake_openai::{home_for, FakeOpenAi};
use serde_json::{json, Value};

/// Longest one run may take before it counts as hung.
const DEADLINE: Duration = Duration::from_mins(1);

/// `path` as the operating system names it, symlinks resolved: the folder a
/// started `lulu` reads as its working directory and saves (a temp folder is
/// under a symlink on macOS, `/var` for `/private/var`).
fn real(path: &Path) -> PathBuf {
    dunce::canonicalize(path).expect("a folder that is there")
}

/// What `where.txt` says in the folder the session was saved in, and in the
/// one `lulu` is started from.
const SAVED_MARKER: &str = "the-saved-folder";
const STARTED_MARKER: &str = "the-started-folder";

async fn one_shot(home: &Path, workspace: &Path, flags: &[&str]) -> std::process::Output {
    let run = tokio::process::Command::new(env!("CARGO_BIN_EXE_lulu"))
        .args(flags)
        .args(["-1", "read where.txt"])
        .envs(common::home_env(home))
        .env("LULU_KEYRING", "memory")
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        // As the folder is saved and named: Windows keeps the short names
        // (`RUNNER~1`) of a working directory it was given.
        .current_dir(real(workspace))
        .kill_on_drop(true)
        .output();
    tokio::time::timeout(DEADLINE, run)
        .await
        .expect("lulu finished before the deadline")
        .expect("run lulu")
}

/// A folder holding `where.txt` with `marker` in it.
fn folder_saying(marker: &str) -> tempfile::TempDir {
    let folder = tempfile::tempdir().expect("a folder");
    std::fs::write(folder.path().join("where.txt"), format!("{marker}\n")).expect("where.txt");
    folder
}

/// The log of the one session saved under `home`, and its id.
fn the_session(home: &Path) -> (PathBuf, String) {
    let logs: Vec<PathBuf> = std::fs::read_dir(home.join(".lulu/sessions"))
        .expect("the sessions folder")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .collect();
    assert_eq!(logs.len(), 1, "{logs:?}");
    let id = logs[0]
        .file_stem()
        .expect("a name")
        .to_string_lossy()
        .into_owned();
    (logs[0].clone(), id)
}

/// The `cwd` of every record of `log` that names one.
fn saved_folders(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .expect("the log")
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|record| record["cwd"].as_str().map(str::to_string))
        .collect()
}

/// The text of the last tool result the fake was sent.
fn last_read(fake: &FakeOpenAi) -> String {
    fake.requests()
        .iter()
        .filter_map(|request| request["messages"].as_array())
        .flatten()
        .filter(|message| message["role"] == "tool")
        .map(|message| message["content"].to_string())
        .next_back()
        .expect("a tool result")
}

/// A session saved in `saved` by a first one-shot run there.
async fn saved_in(home: &Path, saved: &Path, fake: &FakeOpenAi) -> (PathBuf, String) {
    let first = one_shot(home, saved, &[]).await;
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(last_read(fake).contains(SAVED_MARKER));
    the_session(home)
}

#[tokio::test]
async fn a_resumed_session_runs_in_the_folder_it_was_saved_in_and_says_so() {
    let fake = FakeOpenAi::start_calling("read", &json!({"path": "where.txt"})).await;
    let home = home_for(&fake.base_url, "manual");
    let saved = folder_saying(SAVED_MARKER);
    let started = folder_saying(STARTED_MARKER);
    let (log, id) = saved_in(home.path(), saved.path(), &fake).await;

    let output = one_shot(home.path(), started.path(), &["--session", &id]).await;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let read = last_read(&fake);
    assert!(
        read.contains(SAVED_MARKER) && !read.contains(STARTED_MARKER),
        "the read resolved in the saved folder: {read}"
    );
    let notice = format!(
        "Session {id} runs in {}, the folder it was saved in.",
        real(saved.path()).display()
    );
    assert_eq!(stderr.matches(&notice).count(), 1, "{stderr}");
    let saved_path = real(saved.path()).to_string_lossy().into_owned();
    assert!(
        saved_folders(&log).iter().all(|cwd| *cwd == saved_path),
        "every save names the saved folder: {:?}",
        saved_folders(&log)
    );
    assert!(
        !started.path().join(".lulu").exists(),
        "nothing of the session is in the folder lulu started in"
    );

    // Started in the folder it was saved in, there is nothing to say.
    let output = one_shot(home.path(), saved.path(), &["--session", &id]).await;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(!stderr.contains("the folder it was saved in"), "{stderr}");
}

#[tokio::test]
async fn a_session_whose_folder_is_gone_is_refused_before_any_model_call() {
    let fake = FakeOpenAi::start_calling("read", &json!({"path": "where.txt"})).await;
    let home = home_for(&fake.base_url, "manual");
    let parent = tempfile::tempdir().expect("a parent");
    let saved = real(parent.path()).join("project");
    std::fs::create_dir(&saved).expect("the saved folder");
    std::fs::write(saved.join("where.txt"), SAVED_MARKER).expect("where.txt");
    let started = folder_saying(STARTED_MARKER);
    let (_, id) = saved_in(home.path(), &saved, &fake).await;
    std::fs::remove_dir_all(&saved).expect("the folder goes");
    let asked = fake.requests().len();

    let output = one_shot(home.path(), started.path(), &["--session", &id]).await;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "lulu: Session {id} was saved in {}, which is not there any more",
            saved.display()
        )),
        "{stderr}"
    );
    assert_eq!(fake.requests().len(), asked, "no model call");
}

#[tokio::test]
async fn a_session_that_recorded_no_folder_runs_where_lulu_started_and_says_so() {
    let fake = FakeOpenAi::start_calling("read", &json!({"path": "where.txt"})).await;
    let home = home_for(&fake.base_url, "manual");
    let saved = folder_saying(SAVED_MARKER);
    let started = folder_saying(STARTED_MARKER);
    let (log, id) = saved_in(home.path(), saved.path(), &fake).await;
    // A log whose records name no folder, as one saved before it was kept.
    let mut unrecorded = String::new();
    for line in std::fs::read_to_string(&log).expect("the log").lines() {
        let mut record: Value = serde_json::from_str(line).expect("a record");
        if record.get("cwd").is_some() {
            record["cwd"] = json!("");
        }
        unrecorded.push_str(&record.to_string());
        unrecorded.push('\n');
    }
    std::fs::write(&log, unrecorded).expect("rewrite the log");

    let output = one_shot(home.path(), started.path(), &["--session", &id]).await;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(last_read(&fake).contains(STARTED_MARKER));
    let notice = format!(
        "Session {id} has no saved folder; it runs here, in {}.",
        real(started.path()).display()
    );
    assert_eq!(stderr.matches(&notice).count(), 1, "{stderr}");
}
