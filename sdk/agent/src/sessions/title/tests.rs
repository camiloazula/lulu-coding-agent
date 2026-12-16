//! `/title`: naming and clearing a session, the refusals, and a worktree's branch.

use std::path::Path;

use capability_memory::FileMemory;
use model::Message;

use super::*;

async fn saved() -> (tempfile::TempDir, FileMemory, String) {
    let home = tempfile::tempdir().unwrap();
    let memory = FileMemory::at(home.path().to_path_buf());
    let id = memory.reserve_session_id(Path::new("/w")).await.unwrap();
    memory
        .save_transcript(&id, &[Message::user("fix the bridge")], "m", "/w")
        .await
        .unwrap();
    (home, memory, id)
}

#[tokio::test]
async fn words_name_the_saved_session_and_say_so() {
    let (_home, memory, id) = saved().await;
    let said = set(&memory, Some(&id), "  Bridge   rewrite ").await;
    assert_eq!(said.unwrap(), "Session titled: Bridge rewrite".to_string());
    assert_eq!(
        memory.session_meta(&id).await.unwrap().title.as_deref(),
        Some("Bridge rewrite")
    );
}

#[tokio::test]
async fn clear_takes_the_name_back() {
    let (_home, memory, id) = saved().await;
    set(&memory, Some(&id), "Bridge rewrite").await.unwrap();
    let said = set(&memory, Some(&id), " --CLEAR ").await;
    assert_eq!(said.unwrap(), present::TITLE_CLEARED.to_string());
    assert_eq!(
        memory.session_meta(&id).await.unwrap().title.as_deref(),
        Some("fix the bridge")
    );
    assert_eq!(
        set(&memory, None, "--clear").await.unwrap_err().to_string(),
        present::TITLE_NOTHING_SAVED
    );
}

#[tokio::test]
async fn no_words_no_session_or_nothing_saved_name_nothing_and_say_why() {
    let (_home, memory, id) = saved().await;
    assert_eq!(
        set(&memory, Some(&id), "  ").await.unwrap_err().to_string(),
        present::TITLE_USAGE
    );
    assert_eq!(
        set(&memory, None, "a name").await.unwrap_err().to_string(),
        present::TITLE_NOTHING_SAVED
    );
    assert_eq!(
        set(&memory, Some("never-saved"), "a name")
            .await
            .unwrap_err()
            .to_string(),
        present::TITLE_NOTHING_SAVED
    );
    assert_eq!(
        set(&memory, Some("../x"), "a name")
            .await
            .unwrap_err()
            .to_string(),
        present::TITLE_NOTHING_SAVED,
        "an id that names no session is no session"
    );
    assert_eq!(
        memory.session_meta(&id).await.unwrap().title.as_deref(),
        Some("fix the bridge")
    );
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.email=t@example.com", "-c", "user.name=T"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// A session saved from inside a worktree of a repository, with the
/// worktree's folder and the repository.
async fn in_worktree(home: &Path) -> (tempfile::TempDir, std::path::PathBuf, FileMemory, String) {
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q", "-b", "main"]);
    git(repo.path(), &["commit", "-q", "--allow-empty", "-m", "one"]);
    let made = worktree::add(repo.path(), "ab12cd34").unwrap();
    let memory = FileMemory::at(home.to_path_buf());
    let id = memory.reserve_session_id(&made.folder).await.unwrap();
    memory
        .save_transcript(
            &id,
            &[Message::user("wrap the chips")],
            "m",
            &made.folder.to_string_lossy(),
        )
        .await
        .unwrap();
    (repo, made.folder, memory, id)
}

#[tokio::test]
async fn titling_a_session_in_a_worktree_renames_its_branch_while_it_may_be() {
    let home = tempfile::tempdir().unwrap();
    let (_repo, folder, memory, id) = in_worktree(home.path()).await;
    let said = set(&memory, Some(&id), "Chips wrap under 760").await;
    assert_eq!(
        said.unwrap(),
        "Session titled: Chips wrap under 760".to_string()
    );
    assert_eq!(
        git(&folder, &["branch", "--show-current"]),
        "lulu/chips-wrap-under-760"
    );

    // Clearing the title leaves the branch as it is.
    set(&memory, Some(&id), "--clear").await.unwrap();
    assert_eq!(
        git(&folder, &["branch", "--show-current"]),
        "lulu/chips-wrap-under-760"
    );

    // With a commit of its own the branch keeps its name; the title is set
    // all the same.
    git(&folder, &["commit", "-q", "--allow-empty", "-m", "work"]);
    let said = set(&memory, Some(&id), "Another name").await;
    assert_eq!(said.unwrap(), "Session titled: Another name".to_string());
    assert_eq!(
        git(&folder, &["branch", "--show-current"]),
        "lulu/chips-wrap-under-760"
    );
}

#[tokio::test]
async fn a_title_with_nothing_for_a_branch_or_a_session_outside_a_worktree_renames_nothing() {
    let home = tempfile::tempdir().unwrap();
    let (_repo, folder, memory, id) = in_worktree(home.path()).await;
    set(&memory, Some(&id), "日本語").await.unwrap();
    assert_eq!(git(&folder, &["branch", "--show-current"]), "lulu/ab12cd34");

    let (_other_home, plain, plain_id) = saved().await;
    set(&plain, Some(&plain_id), "Bridge rewrite")
        .await
        .unwrap();
}
