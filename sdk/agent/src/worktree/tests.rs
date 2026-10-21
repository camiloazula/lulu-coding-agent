use std::process::Command;

use super::*;

/// `git` in `dir`, as a test of a repository needs it: a committer, no signing.
fn sh(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.email=t@example.com",
            "-c",
            "user.name=T",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// A repository on `main` with one commit.
fn repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    sh(dir.path(), &["init", "-q", "-b", "main"]);
    std::fs::write(dir.path().join("a.txt"), "one\n").unwrap();
    sh(dir.path(), &["add", "a.txt"]);
    sh(dir.path(), &["commit", "-q", "-m", "one"]);
    dir
}

fn exclude(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(".git/info/exclude")).unwrap_or_default()
}

#[test]
fn a_worktree_is_a_folder_and_a_branch_of_the_workspace_and_the_exclude_line_is_written_once() {
    let repo = repository();
    let made = add(repo.path(), "ab12cd34").unwrap();
    assert_eq!(made.name, "ab12cd34");
    assert_eq!(made.folder, repo.path().join(".lulu/worktrees/ab12cd34"));
    assert_eq!(made.branch.as_deref(), Some("lulu/ab12cd34"));
    assert!(made.folder.join("a.txt").is_file(), "a checkout of HEAD");
    assert_eq!(
        sh(&made.folder, &["branch", "--show-current"]),
        "lulu/ab12cd34"
    );
    assert_eq!(exclude(repo.path()).matches(".lulu/").count(), 1);
    assert_eq!(
        sh(repo.path(), &["status", "--porcelain"]),
        "",
        "the worktrees are not untracked files of the workspace"
    );

    add(repo.path(), "ef56ab78").unwrap();
    assert_eq!(
        exclude(repo.path()).matches(".lulu/").count(),
        1,
        "written once"
    );
    assert_eq!(
        add(repo.path(), "ab12cd34"),
        Err(Refusal::Exists("ab12cd34".to_string()))
    );
}

#[test]
fn a_repository_that_ignores_the_folder_already_is_left_alone() {
    let repo = repository();
    std::fs::write(repo.path().join(".gitignore"), ".lulu/\n").unwrap();
    add(repo.path(), "one").unwrap();
    assert_eq!(exclude(repo.path()).matches(".lulu/").count(), 0);
}

#[test]
fn an_exclude_file_without_a_final_newline_keeps_its_last_line() {
    let repo = repository();
    std::fs::create_dir_all(repo.path().join(".git/info")).unwrap();
    std::fs::write(repo.path().join(".git/info/exclude"), "*.swp").unwrap();
    add(repo.path(), "one").unwrap();
    assert_eq!(exclude(repo.path()), "*.swp\n.lulu/\n");
}

#[test]
fn outside_a_repository_and_with_a_bad_name_nothing_is_made() {
    let plain = tempfile::tempdir().unwrap();
    assert_eq!(add(plain.path(), "one"), Err(Refusal::NotARepository));
    assert!(!plain.path().join(".lulu").exists());
    assert!(list(plain.path()).is_empty());

    let repo = repository();
    for bad in ["", "a/b", "..", "has space"] {
        assert!(
            matches!(add(repo.path(), bad), Err(Refusal::Failed(_))),
            "{bad:?}"
        );
    }
    assert!(!repo.path().join(".lulu").exists());
}

#[test]
fn a_repository_with_no_commit_says_what_git_says() {
    let dir = tempfile::tempdir().unwrap();
    sh(dir.path(), &["init", "-q", "-b", "main"]);
    let refused = add(dir.path(), "one").unwrap_err();
    assert!(matches!(refused, Refusal::Failed(_)), "{refused:?}");
    assert!(refused.words().starts_with("Worktree failed: "));
}

#[test]
fn the_worktrees_of_a_workspace_are_listed_with_their_branches() {
    let repo = repository();
    assert!(list(repo.path()).is_empty());
    add(repo.path(), "one").unwrap();
    add(repo.path(), "two").unwrap();
    // A worktree elsewhere is not the workspace's.
    let elsewhere = tempfile::tempdir().unwrap();
    sh(
        repo.path(),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "other",
            &elsewhere.path().join("w").to_string_lossy(),
        ],
    );
    let listed = list(repo.path());
    let names: Vec<_> = listed.iter().map(|tree| tree.name.as_str()).collect();
    assert_eq!(names, ["one", "two"]);
    assert_eq!(listed[0].branch.as_deref(), Some("lulu/one"));
    assert_eq!(
        current_branch(repo.path(), "two").as_deref(),
        Some("lulu/two")
    );
    assert_eq!(current_branch(repo.path(), "none"), None);
}

#[test]
fn the_branch_follows_the_title_while_it_has_no_commit_of_its_own() {
    let repo = repository();
    let made = add(repo.path(), "ab12cd34").unwrap();
    assert_eq!(
        rename_branch(repo.path(), "ab12cd34", "chips-wrap"),
        Ok("lulu/chips-wrap".to_string())
    );
    assert_eq!(
        sh(&made.folder, &["branch", "--show-current"]),
        "lulu/chips-wrap"
    );
    assert_eq!(
        sh(repo.path(), &["branch", "--list", "lulu/ab12cd34"]),
        "",
        "the old name is gone"
    );
    // The same name again, and a second title while it may still.
    assert_eq!(
        rename_branch(repo.path(), "ab12cd34", "chips-wrap"),
        Ok("lulu/chips-wrap".to_string())
    );
    assert_eq!(
        rename_branch(repo.path(), "ab12cd34", "wrap-chips"),
        Ok("lulu/wrap-chips".to_string())
    );
    // Work that is not committed does not stop it: the branch has no commit.
    std::fs::write(made.folder.join("new.txt"), "x").unwrap();
    assert_eq!(
        rename_branch(repo.path(), "ab12cd34", "third"),
        Ok("lulu/third".to_string())
    );
}

#[test]
fn a_commit_of_its_own_a_push_a_taken_name_or_a_switched_branch_stop_the_rename() {
    let repo = repository();
    let made = add(repo.path(), "one").unwrap();

    // A name another branch has.
    sh(repo.path(), &["branch", "lulu/taken"]);
    assert_eq!(
        rename_branch(repo.path(), "one", "taken"),
        Err(Refusal::Taken("lulu/taken".to_string()))
    );
    assert_eq!(
        rename_branch(repo.path(), "one", "!!"),
        Err(Refusal::NoName)
    );

    // Pushed: a remote-tracking branch of its name.
    sh(
        &made.folder,
        &["update-ref", "refs/remotes/origin/lulu/one", "HEAD"],
    );
    assert_eq!(
        rename_branch(repo.path(), "one", "later"),
        Err(Refusal::Pushed("lulu/one".to_string()))
    );
    sh(
        &made.folder,
        &["update-ref", "-d", "refs/remotes/origin/lulu/one"],
    );

    // A commit nothing else has.
    std::fs::write(made.folder.join("b.txt"), "two\n").unwrap();
    sh(&made.folder, &["add", "b.txt"]);
    sh(&made.folder, &["commit", "-q", "-m", "two"]);
    assert_eq!(
        rename_branch(repo.path(), "one", "later"),
        Err(Refusal::HasCommits("lulu/one".to_string()))
    );
    // Merged into the workspace's branch, the commit is nobody's alone.
    sh(repo.path(), &["merge", "-q", "lulu/one"]);
    assert_eq!(
        rename_branch(repo.path(), "one", "later"),
        Ok("lulu/later".to_string())
    );

    // Somebody switched the worktree to a branch of their own.
    sh(&made.folder, &["checkout", "-q", "-b", "feature"]);
    assert_eq!(
        rename_branch(repo.path(), "one", "again"),
        Err(Refusal::NotOurs("feature".to_string()))
    );
}

#[test]
fn removing_drops_the_folder_and_keeps_the_branch() {
    let repo = repository();
    let made = add(repo.path(), "one").unwrap();
    remove(repo.path(), "one", false).unwrap();
    assert!(!made.folder.exists());
    assert_eq!(
        sh(repo.path(), &["branch", "--list", "lulu/one"]),
        "lulu/one"
    );
    assert!(list(repo.path()).is_empty());
    // Gone already: git's record is pruned and that is all.
    add(repo.path(), "two").unwrap();
    std::fs::remove_dir_all(folder_of(repo.path(), "two")).unwrap();
    remove(repo.path(), "two", false).unwrap();
    assert!(list(repo.path()).is_empty());
}

#[test]
fn leaving_asks_about_uncommitted_files_and_a_forced_removal_takes_them() {
    let repo = repository();
    let made = add(repo.path(), "one").unwrap();
    assert_eq!(leaving(repo.path(), "one"), Ok(Leaving::Clean));
    assert_eq!(is_clean(repo.path(), "one"), Ok(true));

    std::fs::write(made.folder.join("a.txt"), "changed\n").unwrap();
    std::fs::write(made.folder.join("new.txt"), "x").unwrap();
    assert_eq!(is_clean(repo.path(), "one"), Ok(false));
    let Ok(Leaving::Uncommitted(lines)) = leaving(repo.path(), "one") else {
        panic!("uncommitted work is asked about");
    };
    assert_eq!(lines, [" M a.txt", "?? new.txt"]);
    assert_eq!(
        present::worktree_uncommitted(&lines),
        "Uncommitted: a.txt, new.txt. Remove deletes them; the branch is kept."
    );

    assert!(matches!(
        remove(repo.path(), "one", false),
        Err(Refusal::Failed(_))
    ));
    assert!(
        made.folder.exists(),
        "git does not take uncommitted work unasked"
    );
    remove(repo.path(), "one", true).unwrap();
    assert_eq!(leaving(repo.path(), "one"), Ok(Leaving::Gone));
}

#[test]
fn a_commit_is_not_uncommitted_work() {
    let repo = repository();
    let made = add(repo.path(), "one").unwrap();
    std::fs::write(made.folder.join("b.txt"), "two\n").unwrap();
    sh(&made.folder, &["add", "b.txt"]);
    sh(&made.folder, &["commit", "-q", "-m", "two"]);
    assert_eq!(
        leaving(repo.path(), "one"),
        Ok(Leaving::Clean),
        "its branch keeps the commit"
    );
}

#[test]
fn a_session_in_a_worktree_belongs_to_the_workspace_it_was_made_in() {
    let cwd = Path::new("/work/lulu/.lulu/worktrees/ab12cd34");
    assert_eq!(
        of_cwd(cwd),
        Some((PathBuf::from("/work/lulu"), "ab12cd34".to_string()))
    );
    assert_eq!(
        of_cwd(&cwd.join("src/deep")),
        Some((PathBuf::from("/work/lulu"), "ab12cd34".to_string())),
        "a folder in the worktree is the worktree's"
    );
    assert_eq!(of_cwd(Path::new("/work/lulu")), None);
    assert_eq!(of_cwd(Path::new("/work/lulu/.lulu/worktrees")), None);
    assert_eq!(of_cwd(Path::new("/work/lulu/.lulu/worktrees/..")), None);
    // A worktree of a worktree belongs to the one it was made from.
    assert_eq!(
        of_cwd(Path::new("/w/.lulu/worktrees/a/.lulu/worktrees/b")),
        Some((PathBuf::from("/w/.lulu/worktrees/a"), "b".to_string()))
    );
    assert!(belongs_to(cwd, Path::new("/work/lulu")));
    assert!(!belongs_to(cwd, Path::new("/work/coco")));
    assert!(!belongs_to(
        Path::new("/work/lulu"),
        Path::new("/work/lulu")
    ));
}

#[test]
fn a_symbolic_link_to_the_workspace_is_the_workspace() {
    let repo = repository();
    let links = tempfile::tempdir().unwrap();
    let link = links.path().join("lulu");
    std::os::unix::fs::symlink(repo.path(), &link).unwrap();
    assert!(belongs_to(&folder_of(repo.path(), "one"), &link));
    assert!(belongs_to(&folder_of(&link, "one"), repo.path()));
}

#[test]
fn a_title_becomes_a_branch_name_of_letters_digits_and_dashes() {
    assert_eq!(
        slug("Chips wrap under 760"),
        Some("chips-wrap-under-760".into())
    );
    assert_eq!(
        slug("  Chips take syn_* colours "),
        Some("chips-take-syn-colours".into())
    );
    assert_eq!(slug("--a  --  b--"), Some("a-b".into()));
    assert_eq!(slug("¿Qué?"), Some("qu".into()));
    assert_eq!(slug("日本語"), None);
    assert_eq!(slug("   "), None);
    let long = slug(&"word ".repeat(30)).unwrap();
    assert!(long.len() <= SLUG_MAX && !long.ends_with('-'), "{long}");
}

#[test]
fn fresh_names_are_short_distinct_and_usable() {
    let (a, b) = (fresh_name(), fresh_name());
    assert_eq!(a.len(), NAME_LEN);
    assert_ne!(a, b);
    assert!(valid_name(&a));
    assert_eq!(branch_for(&a), format!("lulu/{a}"));
}

#[test]
fn every_refusal_has_its_words() {
    assert_eq!(Refusal::NoGit.words(), present::WORKTREE_NO_GIT);
    assert_eq!(
        Refusal::NotARepository.to_string(),
        present::WORKTREE_NOT_A_REPOSITORY
    );
    for refusal in [
        Refusal::Exists("x".into()),
        Refusal::NotOurs("x".into()),
        Refusal::HasCommits("x".into()),
        Refusal::Pushed("x".into()),
        Refusal::Taken("x".into()),
        Refusal::NoName,
        Refusal::Failed("why".into()),
    ] {
        assert!(refusal.words().ends_with('.') || refusal.words().contains("why"));
    }
    assert_eq!(
        present::worktree_removed(Some("lulu/x")),
        "Removed the worktree; lulu/x is kept."
    );
    assert_eq!(present::worktree_removed(None), "Removed the worktree.");
    assert!(
        present::worktree_gone("/w/.lulu/worktrees/a").contains("runs in the workspace's folder")
    );
}
