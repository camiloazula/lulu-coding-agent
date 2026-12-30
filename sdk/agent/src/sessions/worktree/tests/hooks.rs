//! No hook of the repository runs under the `git` that makes, renames and removes a worktree.

use std::path::Path;

use super::*;

/// The hooks written: a checkout runs the first, every change of a ref the second.
const HOOKS: [&str; 2] = ["post-checkout", "reference-transaction"];

/// Write each of [`HOOKS`] in `folder`: run, it adds its name to `log`.
fn write_hooks(folder: &Path, log: &Path) {
    std::fs::create_dir_all(folder).unwrap();
    // The `sh` of git for Windows reads `/` in a path, not `\`.
    let log = log.to_string_lossy().replace('\\', "/");
    for name in HOOKS {
        let hook = folder.join(name);
        std::fs::write(&hook, format!("#!/bin/sh\necho {name} >> '{log}'\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
}

/// Plain git runs each hook of `repo`; lulu's worktree calls run none.
fn only_plain_git_runs_the_hooks(repo: &Path, log: &Path) {
    let elsewhere = tempfile::tempdir().unwrap();
    let plain = elsewhere
        .path()
        .join("plain")
        .to_string_lossy()
        .into_owned();
    sh(repo, &["worktree", "add", "-q", "-b", "plain", &plain]);
    let ran = std::fs::read_to_string(log).unwrap_or_default();
    for name in HOOKS {
        assert!(ran.lines().any(|line| line == name), "{name}: {ran:?}");
    }
    sh(repo, &["worktree", "remove", &plain]);
    sh(repo, &["branch", "-q", "-D", "plain"]);
    std::fs::remove_file(log).unwrap();

    add(repo, "one").unwrap();
    rename_branch(repo, "one", "renamed").unwrap();
    remove(repo, "one", false).unwrap();
    // `abandon` also deletes the branch.
    add(repo, "two").unwrap();
    abandon(repo, "two", false);
    assert_eq!(sh(repo, &["branch", "--list", "lulu/two"]), "");
    assert_eq!(std::fs::read_to_string(log).unwrap_or_default(), "");
}

#[test]
fn a_hook_in_the_git_folder_does_not_run() {
    let repo = repository();
    let elsewhere = tempfile::tempdir().unwrap();
    let log = elsewhere.path().join("ran");
    write_hooks(&repo.path().join(".git/hooks"), &log);
    only_plain_git_runs_the_hooks(repo.path(), &log);
}

/// Husky's layout: tracked files, which a command in the sandbox can edit.
#[test]
fn a_hook_in_a_tracked_hooks_path_does_not_run() {
    let repo = repository();
    let elsewhere = tempfile::tempdir().unwrap();
    let log = elsewhere.path().join("ran");
    write_hooks(&repo.path().join(".husky"), &log);
    sh(repo.path(), &["add", ".husky"]);
    sh(repo.path(), &["commit", "-q", "-m", "hooks"]);
    sh(repo.path(), &["config", "core.hooksPath", ".husky"]);
    only_plain_git_runs_the_hooks(repo.path(), &log);
}
