use std::process::Command;

use super::*;

mod hooks;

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
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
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
    sh(dir.path(), &["config", "core.autocrlf", "false"]);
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
        Err(WorktreeRefusal::Exists("ab12cd34".to_string()))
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
    assert_eq!(
        add(plain.path(), "one"),
        Err(WorktreeRefusal::NotARepository)
    );
    assert!(!plain.path().join(".lulu").exists());
    assert!(list(plain.path()).is_empty());

    let repo = repository();
    for bad in ["", "a/b", "..", "has space"] {
        assert!(
            matches!(add(repo.path(), bad), Err(WorktreeRefusal::Failed(_))),
            "{bad:?}"
        );
    }
    assert!(!repo.path().join(".lulu").exists());
}

#[test]
fn a_repository_with_no_commit_is_refused_in_plain_words_and_left_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    sh(dir.path(), &["init", "-q", "-b", "main"]);
    let refused = add(dir.path(), "one").unwrap_err();
    assert_eq!(refused, WorktreeRefusal::NoCommit);
    assert_eq!(refused.words(), present::WORKTREE_NO_COMMIT);
    assert!(
        !dir.path().join(".git/info/exclude").exists() || !exclude(dir.path()).contains(".lulu/"),
        "the exclude file is written once a worktree is made"
    );
    assert!(!dir.path().join(".lulu").exists());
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
        Err(WorktreeRefusal::Taken("lulu/taken".to_string()))
    );
    assert_eq!(
        rename_branch(repo.path(), "one", "!!"),
        Err(WorktreeRefusal::NoName)
    );

    // Pushed: a remote-tracking branch of its name.
    sh(
        &made.folder,
        &["update-ref", "refs/remotes/origin/lulu/one", "HEAD"],
    );
    assert_eq!(
        rename_branch(repo.path(), "one", "later"),
        Err(WorktreeRefusal::Pushed("lulu/one".to_string()))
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
        Err(WorktreeRefusal::HasCommits("lulu/one".to_string()))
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
        Err(WorktreeRefusal::NotOurs("feature".to_string()))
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
    assert_eq!(plan(repo.path(), "one", false), Plan::Remove);

    std::fs::write(made.folder.join("a.txt"), "changed\n").unwrap();
    std::fs::write(made.folder.join("new.txt"), "x").unwrap();
    let Plan::Ask(lines) = plan(repo.path(), "one", false) else {
        panic!("uncommitted work is asked about");
    };
    assert_eq!(lines, [" M a.txt", "?? new.txt"]);
    assert_eq!(
        present::worktree_uncommitted(&lines),
        "Uncommitted: a.txt, new.txt. Remove deletes them; the branch is kept."
    );

    assert!(matches!(
        remove(repo.path(), "one", false),
        Err(WorktreeRefusal::Failed(_))
    ));
    assert!(
        made.folder.exists(),
        "git does not take uncommitted work unasked"
    );
    remove(repo.path(), "one", true).unwrap();
    assert_eq!(plan(repo.path(), "one", false), Plan::Gone);
}

/// The person's `status.showUntrackedFiles = no` does not make a worktree of
/// new files read as clean: the check asks for them explicitly.
#[test]
fn untracked_files_count_whatever_the_persons_git_config_says() {
    let repo = repository();
    let made = add(repo.path(), "one").unwrap();
    sh(repo.path(), &["config", "status.showUntrackedFiles", "no"]);
    std::fs::write(made.folder.join("only-new.txt"), "x").unwrap();
    assert_eq!(sh(&made.folder, &["status", "--porcelain"]), "");
    assert_eq!(
        changes(repo.path(), "one").unwrap(),
        ["?? only-new.txt"],
        "the config would have hidden it"
    );
    assert!(matches!(plan(repo.path(), "one", false), Plan::Ask(_)));
}

#[test]
fn a_commit_is_not_uncommitted_work() {
    let repo = repository();
    let made = add(repo.path(), "one").unwrap();
    std::fs::write(made.folder.join("b.txt"), "two\n").unwrap();
    sh(&made.folder, &["add", "b.txt"]);
    sh(&made.folder, &["commit", "-q", "-m", "two"]);
    assert_eq!(
        plan(repo.path(), "one", false),
        Plan::Remove,
        "its branch keeps the commit"
    );
}

/// The one rule: a worktree another session works in stays whatever it holds,
/// a gone folder has its record pruned, a clean one goes unasked, a dirty one
/// goes only if the answer says so and the branch stays every time.
#[test]
fn leave_follows_the_one_rule_for_every_frontend() {
    let repo = repository();
    let branch_there =
        |name: &str| !sh(repo.path(), &["branch", "--list", &format!("lulu/{name}")]).is_empty();

    // Another session in it: left alone, said.
    add(repo.path(), "shared").unwrap();
    let kept = leave(repo.path(), "shared", true, LeaveAnswer::Keep);
    assert_eq!(kept, LeaveOutcome::InUse);
    assert_eq!(kept.words().as_deref(), Some(present::WORKTREE_IN_USE));
    assert!(folder_of(repo.path(), "shared").exists());

    // Clean: removed without a word, the branch kept.
    add(repo.path(), "clean").unwrap();
    let removed = leave(repo.path(), "clean", false, LeaveAnswer::Keep);
    assert_eq!(
        removed,
        LeaveOutcome::Removed {
            branch: Some("lulu/clean".to_string()),
            asked: false
        }
    );
    assert_eq!(removed.words(), None);
    assert!(!folder_of(repo.path(), "clean").exists());
    assert!(branch_there("clean"));

    // Dirty: a batch keeps it, an answer decides.
    let dirty = add(repo.path(), "dirty").unwrap();
    std::fs::write(dirty.folder.join("new.txt"), "x").unwrap();
    assert_eq!(
        leave(repo.path(), "dirty", false, LeaveAnswer::Keep),
        LeaveOutcome::Kept(1)
    );
    let mut asked = Vec::new();
    let mut no = |lines: &[String]| {
        asked.push(lines.to_vec());
        false
    };
    assert_eq!(
        leave(repo.path(), "dirty", false, LeaveAnswer::Ask(&mut no)),
        LeaveOutcome::Kept(1)
    );
    assert_eq!(asked, [["?? new.txt".to_string()]]);
    assert!(dirty.folder.exists());
    let mut yes = |_: &[String]| true;
    let gone = leave(repo.path(), "dirty", false, LeaveAnswer::Ask(&mut yes));
    assert_eq!(
        gone.words().as_deref(),
        Some("Removed the worktree; lulu/dirty is kept.")
    );
    assert!(!dirty.folder.exists() && branch_there("dirty"));

    // Gone: the record is pruned, so the branch can be checked out again.
    add(repo.path(), "vanished").unwrap();
    std::fs::remove_dir_all(folder_of(repo.path(), "vanished")).unwrap();
    assert_eq!(
        leave(repo.path(), "vanished", false, LeaveAnswer::Keep),
        LeaveOutcome::Gone
    );
    sh(repo.path(), &["checkout", "-q", "lulu/vanished"]);
}

#[test]
fn a_batch_says_what_it_kept_and_why() {
    let kept = [
        LeaveOutcome::Kept(2),
        LeaveOutcome::Kept(1),
        LeaveOutcome::InUse,
    ];
    assert_eq!(
        summary(&kept).as_deref(),
        Some(
            "2 worktrees with uncommitted files kept; 1 worktree kept: another session works in it"
        )
    );
    assert_eq!(
        summary(&[LeaveOutcome::Kept(1)]).as_deref(),
        Some("1 worktree with uncommitted files kept")
    );
    assert_eq!(
        summary(&[
            LeaveOutcome::Removed {
                branch: None,
                asked: false
            },
            LeaveOutcome::Gone
        ]),
        None
    );
    let failed = [LeaveOutcome::Failed(WorktreeRefusal::NoName)];
    assert_eq!(summary(&failed), Some(WorktreeRefusal::NoName.words()));
}

/// An empty session's worktree goes with its branch; one touched by hand, or
/// with another session in it, stays.
#[test]
fn an_abandoned_worktree_goes_with_its_branch_unless_it_holds_something() {
    let repo = repository();
    let branch_there =
        |name: &str| !sh(repo.path(), &["branch", "--list", &format!("lulu/{name}")]).is_empty();
    add(repo.path(), "empty").unwrap();
    assert!(matches!(
        abandon(repo.path(), "empty", false),
        LeaveOutcome::Removed { .. }
    ));
    assert!(!folder_of(repo.path(), "empty").exists());
    assert!(!branch_there("empty"), "a branch with nothing on it goes");

    let touched = add(repo.path(), "touched").unwrap();
    std::fs::write(touched.folder.join("new.txt"), "x").unwrap();
    assert_eq!(
        abandon(repo.path(), "touched", false),
        LeaveOutcome::Kept(1)
    );
    assert!(touched.folder.exists() && branch_there("touched"));

    add(repo.path(), "shared").unwrap();
    assert_eq!(abandon(repo.path(), "shared", true), LeaveOutcome::InUse);
    assert!(folder_of(repo.path(), "shared").exists());

    // A commit of its own: the worktree goes, the branch (unmerged) stays.
    let worked = add(repo.path(), "worked").unwrap();
    std::fs::write(worked.folder.join("b.txt"), "two\n").unwrap();
    sh(&worked.folder, &["add", "b.txt"]);
    sh(&worked.folder, &["commit", "-q", "-m", "two"]);
    assert!(matches!(
        abandon(repo.path(), "worked", false),
        LeaveOutcome::Removed { .. }
    ));
    assert!(branch_there("worked"), "git branch -d keeps unmerged work");
}

/// Whether another session works in a worktree is the memory capability's to
/// say: unarchived saved sessions, not the one leaving.
#[tokio::test]
async fn another_saved_session_in_the_worktree_is_found_unless_archived() {
    use capabilities_core::SessionMemory as _;
    let home = tempfile::tempdir().unwrap();
    let memory = capability_memory::FileMemory::at(home.path().to_path_buf());
    let workspace = Path::new("/work/lulu");
    let tree = folder_of(workspace, "ab12cd34");
    for (id, cwd) in [
        ("s1", tree.to_string_lossy().into_owned()),
        ("s2", tree.join("src").to_string_lossy().into_owned()),
        ("s3", "/work/lulu".to_string()),
    ] {
        memory
            .save_transcript(id, &[model::Message::user("hi")], "m", &cwd)
            .await
            .unwrap();
    }
    let except = |ids: &[&str]| -> Vec<String> { ids.iter().map(ToString::to_string).collect() };
    assert!(used_elsewhere(&memory, workspace, "ab12cd34", &except(&["s1"])).await);
    assert!(!used_elsewhere(&memory, workspace, "ab12cd34", &except(&["s1", "s2"])).await);
    assert!(!used_elsewhere(&memory, workspace, "other000", &[]).await);
    memory.set_archived("s2", true).await.unwrap();
    assert!(!used_elsewhere(&memory, workspace, "ab12cd34", &except(&["s1"])).await);
    assert!(used_elsewhere(&memory, workspace, "ab12cd34", &[]).await);
}

/// Leaving by deleting a session: no worktree, no plan; a folder the caller
/// works in (the worktree's own or one inside it) keeps the worktree; else the
/// one rule's plan.
#[tokio::test]
async fn deleting_a_session_plans_its_worktree_unless_the_caller_works_in_it() {
    let home = tempfile::tempdir().unwrap();
    let memory = capability_memory::FileMemory::at(home.path().to_path_buf());
    let repo = repository();
    let made = add(repo.path(), "ab12cd34").unwrap();

    assert_eq!(leaving(&memory, repo.path(), &[]).await, None);
    let plan_with = |working_in: Vec<PathBuf>| {
        let (memory, folder) = (&memory, made.folder.clone());
        async move {
            leaving(memory, &folder, &working_in)
                .await
                .map(|leaving| (leaving.name, leaving.plan))
        }
    };
    assert_eq!(
        plan_with(vec![]).await,
        Some(("ab12cd34".to_string(), Plan::Remove))
    );
    assert_eq!(
        plan_with(vec![repo.path().to_path_buf()]).await,
        Some(("ab12cd34".to_string(), Plan::Remove)),
        "the workspace itself is not the worktree"
    );
    assert_eq!(
        plan_with(vec![made.folder.join("src")]).await,
        Some(("ab12cd34".to_string(), Plan::InUse))
    );
}

/// A folder the caller reaches the worktree through a symbolic link by is in
/// the worktree.
#[cfg(unix)]
#[tokio::test]
async fn a_folder_reached_through_a_symbolic_link_keeps_the_worktree() {
    let home = tempfile::tempdir().unwrap();
    let memory = capability_memory::FileMemory::at(home.path().to_path_buf());
    let repo = repository();
    let made = add(repo.path(), "ab12cd34").unwrap();
    let links = tempfile::tempdir().unwrap();
    let link = links.path().join("elsewhere");
    std::os::unix::fs::symlink(&made.folder, &link).unwrap();

    let leaving = leaving(&memory, &made.folder, &[link]).await.unwrap();
    assert_eq!(leaving.plan, Plan::InUse);
}

/// A worktree whose `.lulu` is a link to another folder is still the folder
/// as it is spelled: the caller's open thread there keeps it.
#[cfg(unix)]
#[tokio::test]
async fn a_folder_spelled_through_a_linked_lulu_folder_keeps_the_worktree() {
    let home = tempfile::tempdir().unwrap();
    let memory = capability_memory::FileMemory::at(home.path().to_path_buf());
    let repo = repository();
    let elsewhere = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), repo.path().join(".lulu")).unwrap();
    let made = add(repo.path(), "ab12cd34").unwrap();
    let folder = folder_of(repo.path(), "ab12cd34");
    assert!(folder.is_dir() && made.folder == folder);

    let leaving = leaving(&memory, &folder, std::slice::from_ref(&folder))
        .await
        .unwrap();
    assert_eq!(leaving.plan, Plan::InUse);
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

#[cfg(unix)]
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
    let (first, second) = (fresh_name(), fresh_name());
    assert_eq!(first.len(), NAME_LEN);
    assert_ne!(first, second);
    assert!(valid_name(&first));
    assert_eq!(branch_for(&first), format!("lulu/{first}"));
}

#[test]
fn every_refusal_has_its_words() {
    assert_eq!(WorktreeRefusal::NoGit.words(), present::WORKTREE_NO_GIT);
    assert_eq!(
        WorktreeRefusal::NotARepository.to_string(),
        present::WORKTREE_NOT_A_REPOSITORY
    );
    for refusal in [
        WorktreeRefusal::Exists("x".into()),
        WorktreeRefusal::NotOurs("x".into()),
        WorktreeRefusal::HasCommits("x".into()),
        WorktreeRefusal::Pushed("x".into()),
        WorktreeRefusal::Taken("x".into()),
        WorktreeRefusal::NoName,
        WorktreeRefusal::Failed("why".into()),
    ] {
        assert!(refusal.words().ends_with('.') || refusal.words().contains("why"));
    }
    assert_eq!(
        present::worktree_removed(Some("lulu/x")),
        "Removed the worktree; lulu/x is kept."
    );
    assert_eq!(present::worktree_removed(None), "Removed the worktree.");
    assert!(present::worktree_gone("/w/.lulu/worktrees/a").contains("runs in the project's folder"));
}

/// A worktree whose folder was deleted is "gone", not "no git": git is never
/// asked in a folder that is not there.
#[test]
fn a_gone_folder_says_it_is_gone_and_not_that_git_is_missing() {
    let repo = repository();
    add(repo.path(), "one").unwrap();
    let folder = folder_of(repo.path(), "one");
    std::fs::remove_dir_all(&folder).unwrap();
    let gone = WorktreeRefusal::Failed(present::worktree_folder_gone(&folder.to_string_lossy()));
    assert_eq!(
        rename_branch(repo.path(), "one", "later"),
        Err(gone.clone())
    );
    assert_eq!(changes(repo.path(), "one"), Err(gone));
    assert_eq!(current_branch(repo.path(), "one"), None);
    assert!(gone_words(&folder).ends_with(" is gone."));
}

fn gone_words(folder: &Path) -> String {
    present::worktree_folder_gone(&folder.to_string_lossy())
}

// -- where a folder stands with git ----------------------------------------------

fn standing(repo: &Path, workspace: Option<&Path>) -> WorktreeStatus {
    status(repo, workspace).unwrap().expect("a repository")
}

#[test]
fn a_clean_repository_with_nothing_to_push_is_clean() {
    let repo = repository();
    let found = standing(repo.path(), None);
    assert_eq!(found.branch.as_deref(), Some("main"));
    assert_eq!((found.changed, found.ahead), (0, 0));
    assert_eq!(found.standing(), WorktreeStanding::Clean);
}

#[test]
fn a_modified_file_and_an_untracked_one_each_make_it_dirty() {
    let repo = repository();
    std::fs::write(repo.path().join("a.txt"), "two\n").unwrap();
    let modified = standing(repo.path(), None);
    assert_eq!(modified.changed, 1);
    assert_eq!(modified.standing(), WorktreeStanding::Dirty);

    sh(repo.path(), &["checkout", "-q", "--", "a.txt"]);
    assert_eq!(
        standing(repo.path(), None).standing(),
        WorktreeStanding::Clean
    );
    std::fs::create_dir(repo.path().join("new")).unwrap();
    std::fs::write(repo.path().join("new/one.txt"), "x\n").unwrap();
    std::fs::write(repo.path().join("new/two.txt"), "y\n").unwrap();
    let untracked = standing(repo.path(), None);
    assert_eq!(untracked.changed, 2, "each untracked file counts");
    assert_eq!(untracked.standing(), WorktreeStanding::Dirty);
}

#[test]
fn commits_not_pushed_make_a_clean_folder_ahead_and_a_dirty_one_stays_dirty() {
    let remote = tempfile::tempdir().unwrap();
    sh(remote.path(), &["init", "-q", "--bare", "-b", "main"]);
    let repo = repository();
    sh(
        repo.path(),
        &["remote", "add", "origin", &remote.path().to_string_lossy()],
    );
    sh(repo.path(), &["push", "-q", "-u", "origin", "main"]);
    assert_eq!(
        standing(repo.path(), None).standing(),
        WorktreeStanding::Clean
    );

    std::fs::write(repo.path().join("b.txt"), "b\n").unwrap();
    sh(repo.path(), &["add", "b.txt"]);
    sh(repo.path(), &["commit", "-q", "-m", "two"]);
    std::fs::write(repo.path().join("c.txt"), "c\n").unwrap();
    sh(repo.path(), &["add", "c.txt"]);
    sh(repo.path(), &["commit", "-q", "-m", "three"]);
    let ahead = standing(repo.path(), None);
    assert_eq!((ahead.changed, ahead.ahead), (0, 2));
    assert_eq!(ahead.standing(), WorktreeStanding::Ahead);

    std::fs::write(repo.path().join("a.txt"), "edited\n").unwrap();
    let both = standing(repo.path(), None);
    assert_eq!((both.changed, both.ahead), (1, 2));
    assert_eq!(
        both.standing(),
        WorktreeStanding::Dirty,
        "uncommitted outranks ahead"
    );
}

#[test]
fn a_worktree_branch_with_no_upstream_is_ahead_of_its_workspaces_branch() {
    let repo = repository();
    let made = add(repo.path(), "ab12cd34").unwrap();
    let fresh = standing(&made.folder, Some(repo.path()));
    assert_eq!(fresh.branch.as_deref(), Some("lulu/ab12cd34"));
    assert_eq!(
        fresh.standing(),
        WorktreeStanding::Clean,
        "nothing of its own yet"
    );

    std::fs::write(made.folder.join("w.txt"), "w\n").unwrap();
    sh(&made.folder, &["add", "w.txt"]);
    sh(&made.folder, &["commit", "-q", "-m", "work"]);
    let shipped = standing(&made.folder, Some(repo.path()));
    assert_eq!((shipped.changed, shipped.ahead), (0, 1));
    assert_eq!(shipped.standing(), WorktreeStanding::Ahead);

    // The workspace's own branch with no upstream is ahead of nothing, and a
    // worktree read without its workspace has nothing to measure against.
    assert_eq!(standing(repo.path(), None).ahead, 0);
    assert_eq!(standing(&made.folder, None).ahead, 0);
}

#[test]
fn a_detached_head_has_no_branch_and_a_folder_outside_a_repository_has_no_status() {
    let repo = repository();
    sh(repo.path(), &["checkout", "-q", "--detach"]);
    assert_eq!(standing(repo.path(), None).branch, None);

    let plain = tempfile::tempdir().unwrap();
    assert_eq!(status(plain.path(), None), Ok(None));
    assert_eq!(status(&plain.path().join("gone"), None), Ok(None));
}
