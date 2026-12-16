use super::*;

fn git(dir: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.email=t@example.com", "-c", "user.name=T"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .status()
        .expect("run git");
    assert!(status.success(), "git {args:?}");
}

#[test]
fn a_worktree_is_made_in_the_folder_and_announced_with_its_branch_and_place() {
    let repo = tempfile::tempdir().expect("a repository");
    git(repo.path(), &["init", "-q", "-b", "main"]);
    git(repo.path(), &["commit", "-q", "--allow-empty", "-m", "one"]);
    let made = make(repo.path()).expect("a worktree");
    assert!(made.folder.starts_with(repo.path().join(".lulu/worktrees")));
    assert!(made.folder.is_dir());
    let branch = made.branch.clone().expect("a branch");
    assert!(branch.starts_with("lulu/"), "{branch}");
    assert_eq!(
        announced(&made),
        format!("worktree {branch} at {}", made.folder.display())
    );
}

#[test]
fn outside_a_repository_it_says_so_in_the_sdks_words() {
    let plain = tempfile::tempdir().expect("a folder");
    assert_eq!(
        make(plain.path()).expect_err("no repository").to_string(),
        agent::present::WORKTREE_NOT_A_REPOSITORY
    );
}

/// A run that saved nothing leaves no worktree behind (and no branch); one
/// a session was saved in, or that holds a file the person made, stays.
#[tokio::test]
async fn a_run_that_saved_nothing_leaves_no_worktree_behind() {
    use agent::capabilities_core::SessionMemory as _;
    let repo = tempfile::tempdir().expect("a repository");
    git(repo.path(), &["init", "-q", "-b", "main"]);
    git(repo.path(), &["commit", "-q", "--allow-empty", "-m", "one"]);
    let home = tempfile::tempdir().expect("a home");
    let memory = capability_memory::FileMemory::at(home.path().to_path_buf());

    let empty = make(repo.path()).expect("a worktree");
    let name = empty.name.clone();
    let outcome = settle(repo.path(), &name, &memory).await;
    assert!(matches!(
        outcome,
        agent::worktree::LeaveOutcome::Removed { .. }
    ));
    assert!(!empty.folder.exists(), "nothing was saved in it");

    // A session saved in it keeps it.
    let used = make(repo.path()).expect("a worktree");
    memory
        .save_transcript(
            "s-1",
            &[agent::Message::user("hi")],
            "m",
            &used.folder.to_string_lossy(),
        )
        .await
        .expect("a saved session");
    let outcome = settle(repo.path(), &used.name, &memory).await;
    assert_eq!(outcome, agent::worktree::LeaveOutcome::InUse);
    assert!(used.folder.exists());

    // A file the person made keeps it too, and it is said.
    let touched = make(repo.path()).expect("a worktree");
    std::fs::write(touched.folder.join("mine.txt"), "x").expect("a file");
    let outcome = settle(repo.path(), &touched.name, &memory).await;
    assert_eq!(outcome, agent::worktree::LeaveOutcome::Kept(1));
    assert!(touched.folder.exists());
}
