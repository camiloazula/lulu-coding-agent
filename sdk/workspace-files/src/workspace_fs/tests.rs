use super::*;
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::fs::symlink;

mod git;
mod locked_jsonl;
mod nofollow;
mod path;
mod walk;

/// A link to the folder `target` at `link`: a symlink on Unix, a junction on
/// Windows, which needs no privilege there.
fn link_folder(target: &Path, link: &Path) {
    #[cfg(unix)]
    symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        // `mklink` reads a `/` as the start of a switch.
        let spelled = |path: &Path| path.components().collect::<PathBuf>();
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([spelled(link), spelled(target)])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
}

/// A repository as git lays it out: `<dir>/.git` is a folder holding a
/// `config` and a `worktrees` folder. Returns the common git directory, as
/// git writes it into a pointer: its real path.
fn repository(dir: &Path, config: &str) -> PathBuf {
    let common = dir.join(".git");
    std::fs::create_dir_all(common.join("worktrees")).unwrap();
    std::fs::write(common.join("config"), config).unwrap();
    dunce::canonicalize(&common).unwrap()
}

const WORKING_TREE: &str = "[core]\n\tbare = false\n";
const BARE: &str = "[core]\n\tbare = true\n";

/// A linked worktree of `common` at `dir`, as `git worktree add` lays it out:
/// the admin folder `<common>/worktrees/<name>` with its `commondir` and the
/// `gitdir` naming the checkout back, and in `dir` a `.git` file pointing at
/// it and a file `marker.rs`.
fn add_worktree(common: &Path, dir: &Path, name: &str) {
    let admin = common.join("worktrees").join(name);
    std::fs::create_dir_all(&admin).unwrap();
    std::fs::write(admin.join("commondir"), "../..\n").unwrap();
    std::fs::write(
        admin.join("gitdir"),
        format!("{}\n", dir.join(".git").display()),
    )
    .unwrap();
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
    std::fs::write(dir.join("marker.rs"), "fn marker() {}\n").unwrap();
}

fn walked(root: &Path, options: &WalkOptions) -> Vec<PathBuf> {
    walk_nofollow(root, options)
        .unwrap()
        .collect::<std::io::Result<Vec<_>>>()
        .unwrap()
        .into_iter()
        .map(|entry| entry.path)
        .collect()
}

fn reaches(paths: &[PathBuf], inside: &Path) -> bool {
    paths.iter().any(|path| path.starts_with(inside))
}

/// The two ways a caller can open the walk up: both still hide a worktree.
fn wide_open() -> WalkOptions {
    WalkOptions {
        include_hidden: true,
        standard_filters: false,
        ..WalkOptions::default()
    }
}

#[cfg(unix)]
fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}
