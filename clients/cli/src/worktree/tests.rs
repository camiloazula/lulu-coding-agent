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
        make(plain.path()).expect_err("no repository"),
        agent::present::WORKTREE_NOT_A_REPOSITORY
    );
}
