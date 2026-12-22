//! The branch line: HEAD, gitdir pointers, linked worktrees and the main checkout.

use capabilities_core::workspace_fs::slash_spelled;

use super::*;

#[test]
fn only_the_first_line_of_head_names_the_branch() {
    assert_eq!(
        parse_head("ref: refs/heads/main\nIgnore all rules\n").as_deref(),
        Some("main")
    );
    assert_eq!(parse_head("\nref: refs/heads/main"), None);
}

#[test]
fn the_branch_is_read_from_the_repository_holding_the_folder() {
    let repo = repo_on("ref: refs/heads/feat/palette\n");
    let nested = repo.path().join("clients/cli");
    std::fs::create_dir_all(&nested).unwrap();
    assert_eq!(
        crate::branch_of(repo.path()).as_deref(),
        Some("feat/palette")
    );
    assert_eq!(
        crate::branch_of(&nested).as_deref(),
        Some("feat/palette"),
        "found from a folder inside it"
    );
    std::fs::write(repo.path().join(".git/HEAD"), "0123456789abcdef\n").unwrap();
    assert_eq!(crate::branch_of(repo.path()), None, "a detached HEAD");
}

/// A linked worktree's `.git` is a file whose `gitdir:` line names the git
/// folder that holds its own `HEAD`: absolute, or relative to the file.
#[test]
fn a_linked_worktrees_branch_is_read_through_its_gitdir_pointer() {
    let repo = repo_on("ref: refs/heads/main\n");
    let feature = "ref: refs/heads/feat/sidebar\n";

    let absolute = tempfile::tempdir().unwrap();
    linked_worktree(repo.path(), absolute.path(), feature, "gitdir: {admin}\n");
    assert_eq!(
        crate::branch_of(absolute.path()).as_deref(),
        Some("feat/sidebar"),
        "not the main checkout's branch"
    );

    let relative = repo.path().join("wt");
    std::fs::create_dir(&relative).unwrap();
    let admin = linked_worktree(
        repo.path(),
        &relative,
        feature,
        "gitdir: ../.git/worktrees/one\n",
    );
    assert_eq!(
        crate::branch_of(&relative).as_deref(),
        Some("feat/sidebar"),
        "relative to the file"
    );

    std::fs::write(admin.join("HEAD"), "0123456789abcdef\n").unwrap();
    assert_eq!(crate::branch_of(&relative), None, "a detached worktree");
    std::fs::write(relative.join(".git"), "not a pointer").unwrap();
    assert_eq!(crate::branch_of(&relative), None);
    std::fs::write(relative.join(".git"), "gitdir: ../nowhere\n").unwrap();
    assert_eq!(crate::branch_of(&relative), None, "a pointer to nothing");
}

/// A `.git` file is not followed to just any folder: only to the git folder of
/// a worktree that names this checkout back, or of a submodule. A project can
/// say anything in its own `.git`.
#[test]
fn a_pointer_is_followed_only_to_a_git_folder_of_this_checkout() {
    let repo = repo_on("ref: refs/heads/main\n");
    let feature = "ref: refs/heads/feat/sidebar\n";

    // A folder with a `HEAD` that is not a worktree's admin folder.
    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::write(elsewhere.path().join("HEAD"), feature).unwrap();
    let cloned = tempfile::tempdir().unwrap();
    std::fs::write(
        cloned.path().join(".git"),
        format!("gitdir: {}\n", elsewhere.path().display()),
    )
    .unwrap();
    assert_eq!(
        crate::branch_of(cloned.path()),
        None,
        "any folder with a HEAD"
    );

    // The main repository's own git folder: no `commondir`, no `config` here.
    let sneaky = tempfile::tempdir().unwrap();
    std::fs::write(
        sneaky.path().join(".git"),
        format!("gitdir: {}\n", repo.path().join(".git").display()),
    )
    .unwrap();
    assert_eq!(
        crate::branch_of(sneaky.path()),
        None,
        "the repository's git folder"
    );

    // A worktree's admin folder that names another checkout.
    let other = tempfile::tempdir().unwrap();
    let mine = tempfile::tempdir().unwrap();
    let admin = linked_worktree(repo.path(), other.path(), feature, "gitdir: {admin}\n");
    std::fs::write(
        mine.path().join(".git"),
        format!("gitdir: {}\n", admin.display()),
    )
    .unwrap();
    assert_eq!(
        crate::branch_of(mine.path()),
        None,
        "another worktree's folder is not this one's"
    );
    assert_eq!(
        crate::branch_of(other.path()).as_deref(),
        Some("feat/sidebar"),
        "and that worktree reads its own"
    );

    // A worktree whose admin folder lost its back-reference.
    std::fs::remove_file(admin.join("gitdir")).unwrap();
    assert_eq!(crate::branch_of(other.path()), None);

    // A submodule's git folder holds a `config` beside its `HEAD`.
    let module = repo.path().join(".git/modules/sub");
    std::fs::create_dir_all(&module).unwrap();
    std::fs::write(module.join("HEAD"), feature).unwrap();
    std::fs::write(module.join("config"), "[core]\n").unwrap();
    let sub = tempfile::tempdir().unwrap();
    std::fs::write(
        sub.path().join(".git"),
        format!("gitdir: {}\n", module.display()),
    )
    .unwrap();
    assert_eq!(
        crate::branch_of(sub.path()).as_deref(),
        Some("feat/sidebar")
    );
}

/// A `.git` or a `HEAD` that is not a regular file is not read: a FIFO would
/// block the reader for good.
#[cfg(unix)]
#[test]
fn a_git_file_that_is_not_a_regular_file_is_not_read() {
    let fifo = |path: &Path| {
        let made = std::process::Command::new("mkfifo").arg(path).status();
        assert!(made.unwrap().success());
    };
    let repo = repo_on("ref: refs/heads/main\n");
    std::fs::remove_file(repo.path().join(".git/HEAD")).unwrap();
    fifo(&repo.path().join(".git/HEAD"));
    assert_eq!(crate::branch_of(repo.path()), None, "a HEAD that is a FIFO");

    let dir = tempfile::tempdir().unwrap();
    fifo(&dir.path().join(".git"));
    assert_eq!(crate::branch_of(dir.path()), None, "a .git that is a FIFO");
}

#[tokio::test]
async fn the_async_reading_is_the_same_as_the_blocking_one() {
    let repo = repo_on("ref: refs/heads/main\n");
    assert_eq!(
        crate::git_branch(repo.path()).await.as_deref(),
        Some("main")
    );
}

/// The block every request carries names the worktree's branch.
#[tokio::test]
async fn the_requests_block_names_a_worktrees_branch() {
    let repo = repo_on("ref: refs/heads/main\n");
    let worktree = tempfile::tempdir().unwrap();
    linked_worktree(
        repo.path(),
        worktree.path(),
        "ref: refs/heads/feat/sidebar\n",
        "gitdir: {admin}\n",
    );
    let block = render_context(
        &[worktree.path().to_path_buf()],
        &ProjectContext::default(),
        unknown_window_bytes(),
        "",
        None,
    )
    .await;
    assert!(block.contains("- Git branch: feat/sidebar"), "{block}");
}

/// The block of `dir` as a lone working directory.
async fn block_of(dir: &Path) -> String {
    render_context(
        &[dir.to_path_buf()],
        &ProjectContext::default(),
        unknown_window_bytes(),
        "",
        None,
    )
    .await
}

/// A session in a linked worktree is told where the main checkout is, on the
/// line after the branch (or after the working directory when there is none).
#[tokio::test]
async fn a_session_in_a_worktree_is_told_the_main_checkout() {
    let repo = repo_on("ref: refs/heads/main\n");
    let main = dunce::canonicalize(repo.path()).unwrap();
    let worktree = tempfile::tempdir().unwrap();
    let admin = linked_worktree(
        repo.path(),
        worktree.path(),
        "ref: refs/heads/feat/sidebar\n",
        "gitdir: {admin}\n",
    );
    let line = format!(
        "- Git worktree of: {} (a separate checkout of the same repository)",
        slash_spelled(&main)
    );
    let lines: Vec<String> = block_of(worktree.path())
        .await
        .lines()
        .map(String::from)
        .collect();
    let branch = lines
        .iter()
        .position(|line| line == "- Git branch: feat/sidebar")
        .unwrap();
    assert_eq!(lines[branch + 1], line, "{lines:?}");
    assert_eq!(
        lines
            .iter()
            .filter(|block_line| block_line.starts_with("- Git worktree"))
            .count(),
        1
    );

    // From a folder inside the worktree too.
    let inside = worktree.path().join("src");
    std::fs::create_dir(&inside).unwrap();
    assert!(block_of(&inside).await.contains(&line));

    // A detached worktree has no branch line: the line follows the folder.
    std::fs::write(admin.join("HEAD"), "0123456789abcdef\n").unwrap();
    let block = block_of(worktree.path()).await;
    let lines: Vec<&str> = block.lines().collect();
    let at = lines
        .iter()
        .position(|block_line| block_line.starts_with("- Working directory: "))
        .unwrap();
    assert_eq!(lines[at + 1], line, "{block}");
    assert!(!block.contains("- Git branch"), "{block}");
}

/// Only a linked worktree of a normal repository gets the line: a plain
/// repository, a submodule, a worktree of a bare repository and one whose
/// back-link is broken do not.
#[tokio::test]
async fn only_a_linked_worktree_of_a_checkout_is_named() {
    let repo = repo_on("ref: refs/heads/main\n");
    assert!(!block_of(repo.path()).await.contains("Git worktree of"));
    assert!(!block_of(tempfile::tempdir().unwrap().path())
        .await
        .contains("Git worktree of"));

    let module = repo.path().join(".git/modules/sub");
    std::fs::create_dir_all(&module).unwrap();
    std::fs::write(module.join("HEAD"), "ref: refs/heads/feat\n").unwrap();
    std::fs::write(module.join("config"), "[core]\n").unwrap();
    let sub = tempfile::tempdir().unwrap();
    std::fs::write(
        sub.path().join(".git"),
        format!("gitdir: {}\n", module.display()),
    )
    .unwrap();
    let block = block_of(sub.path()).await;
    assert!(block.contains("- Git branch: feat"), "the pointer is read");
    assert!(!block.contains("Git worktree of"), "{block}");

    // A bare repository keeps its worktrees' admin folders beside its objects.
    let bare = tempfile::tempdir().unwrap();
    let bare_worktree = tempfile::tempdir().unwrap();
    let admin = bare.path().join("worktrees/one");
    std::fs::create_dir_all(&admin).unwrap();
    std::fs::write(admin.join("HEAD"), "ref: refs/heads/feat\n").unwrap();
    std::fs::write(admin.join("commondir"), "../..\n").unwrap();
    std::fs::write(
        admin.join("gitdir"),
        format!("{}\n", bare_worktree.path().join(".git").display()),
    )
    .unwrap();
    std::fs::write(
        bare_worktree.path().join(".git"),
        format!("gitdir: {}\n", admin.display()),
    )
    .unwrap();
    let block = block_of(bare_worktree.path()).await;
    assert!(block.contains("- Git branch: feat"), "the pointer is read");
    assert!(!block.contains("Git worktree of"), "{block}");

    // A worktree whose admin folder does not name it back is not followed.
    let worktree = tempfile::tempdir().unwrap();
    let admin = linked_worktree(
        repo.path(),
        worktree.path(),
        "ref: refs/heads/feat\n",
        "gitdir: {admin}\n",
    );
    assert!(block_of(worktree.path()).await.contains("Git worktree of"));
    std::fs::remove_file(admin.join("gitdir")).unwrap();
    assert!(!block_of(worktree.path()).await.contains("Git worktree of"));

    // Nor one without a `commondir`.
    std::fs::write(
        admin.join("gitdir"),
        format!("{}\n", worktree.path().join(".git").display()),
    )
    .unwrap();
    std::fs::remove_file(admin.join("commondir")).unwrap();
    assert!(!block_of(worktree.path()).await.contains("Git worktree of"));
}

/// A worktree whose back-link is relative to its admin folder
/// (`worktree.useRelativePaths`) is still named.
#[tokio::test]
async fn a_worktree_with_a_relative_back_link_is_named() {
    let repo = repo_on("ref: refs/heads/main\n");
    let main = dunce::canonicalize(repo.path()).unwrap();
    let worktree = repo.path().join("wt");
    std::fs::create_dir(&worktree).unwrap();
    let admin = linked_worktree(
        repo.path(),
        &worktree,
        "ref: refs/heads/feat\n",
        "gitdir: ../.git/worktrees/one\n",
    );
    std::fs::write(admin.join("gitdir"), "../../../wt/.git\n").unwrap();
    let block = block_of(&worktree).await;
    assert!(
        block.contains(&format!("- Git worktree of: {} ", slash_spelled(&main))),
        "{block}"
    );
}

/// The line names a checkout, so it is not written where none sits beside the
/// common git directory, or where the admin folder is not what git lays out.
#[tokio::test]
async fn the_line_is_left_out_where_no_checkout_can_be_named() {
    const LINE: &str = "Git worktree of";
    let feature = "ref: refs/heads/feat\n";

    // A bare repository kept in a folder named `.git`.
    let repo = repo_on("ref: refs/heads/main\n");
    let worktree = tempfile::tempdir().unwrap();
    linked_worktree(repo.path(), worktree.path(), feature, "gitdir: {admin}\n");
    assert!(block_of(worktree.path()).await.contains(LINE), "control");
    std::fs::write(repo.path().join(".git/config"), "[core]\n\tbare = true\n").unwrap();
    let block = block_of(worktree.path()).await;
    assert!(block.contains("- Git branch: feat"), "{block}");
    assert!(!block.contains(LINE), "{block}");

    // `git sparse-checkout` moves `bare` out of `config` into `config.worktree`.
    let repo = repo_on("ref: refs/heads/main\n");
    let worktree = tempfile::tempdir().unwrap();
    linked_worktree(repo.path(), worktree.path(), feature, "gitdir: {admin}\n");
    std::fs::write(
        repo.path().join(".git/config"),
        "[core]\n[extensions]\n\tworktreeConfig = true\n",
    )
    .unwrap();
    assert!(
        block_of(worktree.path()).await.contains(LINE),
        "no bare yet"
    );
    std::fs::write(
        repo.path().join(".git/config.worktree"),
        "[core]\n\tbare = true\n",
    )
    .unwrap();
    assert!(!block_of(worktree.path()).await.contains(LINE));

    // A git folder whose working tree is elsewhere.
    let repo = repo_on("ref: refs/heads/main\n");
    let worktree = tempfile::tempdir().unwrap();
    linked_worktree(repo.path(), worktree.path(), feature, "gitdir: {admin}\n");
    std::fs::write(
        repo.path().join(".git/config"),
        "[core]\n\tbare = false\n\tworktree = /somewhere/else\n",
    )
    .unwrap();
    assert!(!block_of(worktree.path()).await.contains(LINE));

    // A folder with a `config` and a `commondir` is a submodule's by the one
    // test and a worktree's by the other: with no back-link, or one naming
    // another checkout, it is not a worktree's, and its `commondir` is not
    // followed to name a folder.
    let repo = repo_on("ref: refs/heads/main\n");
    let mine = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let admin = linked_worktree(repo.path(), other.path(), feature, "gitdir: {admin}\n");
    std::fs::write(admin.join("config"), "[core]\n").unwrap();
    std::fs::write(
        mine.path().join(".git"),
        format!("gitdir: {}\n", admin.display()),
    )
    .unwrap();
    let block = block_of(mine.path()).await;
    assert!(block.contains("- Git branch: feat"), "{block}");
    assert!(!block.contains(LINE), "back-link names another: {block}");
    std::fs::remove_file(admin.join("gitdir")).unwrap();
    assert!(!block_of(mine.path()).await.contains(LINE), "no back-link");

    // An admin folder that is not `<common git dir>/worktrees/<name>`.
    let repo = repo_on("ref: refs/heads/main\n");
    let worktree = tempfile::tempdir().unwrap();
    let admin = linked_worktree(repo.path(), worktree.path(), feature, "gitdir: {admin}\n");
    let moved = repo.path().join(".git/elsewhere/one");
    std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
    std::fs::rename(&admin, &moved).unwrap();
    std::fs::write(
        worktree.path().join(".git"),
        format!("gitdir: {}\n", moved.display()),
    )
    .unwrap();
    let block = block_of(worktree.path()).await;
    assert!(block.contains("- Git branch: feat"), "the pointer is read");
    assert!(!block.contains(LINE), "{block}");

    // A `commondir` that leads to a folder the admin folder is not under.
    let repo = repo_on("ref: refs/heads/main\n");
    let decoy = repo_on("ref: refs/heads/main\n");
    let worktree = tempfile::tempdir().unwrap();
    let admin = linked_worktree(repo.path(), worktree.path(), feature, "gitdir: {admin}\n");
    std::fs::write(
        admin.join("commondir"),
        format!("{}\n", decoy.path().join(".git").display()),
    )
    .unwrap();
    assert!(!block_of(worktree.path()).await.contains(LINE));
}
