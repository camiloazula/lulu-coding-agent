//! `lulu --worktree` end to end: the session runs in a git worktree of the
//! folder `lulu` was started in, on a branch of its own.
//!
//! The real binary runs one-shot against a loopback fake whose tool call is
//! `bash` running `touch marker`, in a throwaway repository with a throwaway
//! `HOME` whose config says `bypass`. The marker appears in the worktree and
//! nowhere else, the session is saved with the worktree as its folder, and
//! outside a repository nothing runs and the SDK's words say why.

#![expect(
    clippy::expect_used,
    reason = "test setup and I/O helpers: a failed step should fail the test loudly"
)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::fake_openai::{home_for, FakeOpenAi};

/// Longest one run may take before it counts as hung.
const DEADLINE: Duration = Duration::from_mins(1);

fn git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.email=t@example.com", "-c", "user.name=T"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .expect("run git");
    assert!(output.status.success(), "git {args:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn repository() -> tempfile::TempDir {
    let repo = tempfile::tempdir().expect("a repository");
    git(repo.path(), &["init", "-q", "-b", "main"]);
    std::fs::write(repo.path().join("a.txt"), "one\n").expect("a file");
    git(repo.path(), &["add", "a.txt"]);
    git(repo.path(), &["commit", "-q", "-m", "one"]);
    repo
}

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

/// The `cwd` of every session saved under `home`.
fn saved_folders(home: &Path) -> Vec<PathBuf> {
    let Ok(dir) = std::fs::read_dir(home.join(".lulu/sessions")) else {
        return Vec::new();
    };
    dir.filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .filter_map(|path| {
            // The folder of the last record that names one.
            std::fs::read_to_string(path)
                .ok()?
                .lines()
                .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
                .filter_map(|record| record["cwd"].as_str().map(PathBuf::from))
                .next_back()
        })
        .collect()
}

#[tokio::test]
async fn the_session_runs_in_a_worktree_and_the_folder_it_started_in_is_left_alone() {
    let fake = FakeOpenAi::start("touch marker").await;
    let home = home_for(&fake.base_url, "bypass");
    let repo = repository();

    let output = one_shot(home.path(), repo.path(), &["--worktree"]).await;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("lulu: worktree lulu/"), "{stderr}");

    let trees: Vec<PathBuf> = std::fs::read_dir(repo.path().join(".lulu/worktrees"))
        .expect("the worktrees folder")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    assert_eq!(trees.len(), 1, "{trees:?}");
    assert!(
        trees[0].join("marker").exists(),
        "the command ran in the worktree; stderr: {stderr}"
    );
    assert!(
        !repo.path().join("marker").exists(),
        "and not in the folder lulu started in"
    );
    assert_eq!(
        git(repo.path(), &["status", "--porcelain"]),
        "",
        "the worktree is not an untracked folder of the workspace"
    );
    let name = trees[0].file_name().expect("a name").to_string_lossy();
    assert_eq!(
        git(&trees[0], &["branch", "--show-current"]),
        format!("lulu/{name}")
    );

    let folders = saved_folders(home.path());
    assert!(
        folders.iter().any(|cwd| cwd.ends_with(&*name)),
        "the session is saved with the worktree as its folder: {folders:?}"
    );
}

#[tokio::test]
async fn outside_a_repository_nothing_runs_and_the_words_say_why() {
    let fake = FakeOpenAi::start("touch marker").await;
    let home = home_for(&fake.base_url, "bypass");
    let plain = tempfile::tempdir().expect("a folder");

    let output = one_shot(home.path(), plain.path(), &["--worktree"]).await;
    assert_eq!(output.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("not in one"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!plain.path().join(".lulu").exists());
    assert!(!plain.path().join("marker").exists());
    assert!(fake.requests().is_empty(), "no model call");
}
