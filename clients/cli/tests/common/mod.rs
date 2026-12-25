//! Throwaway homes for the tests that spawn `lulu`, and throwaway workspaces
//! for the manual live checks (`dogfood.rs`, `live_resume.rs`). A live run
//! lets the configured model use its tools, so it runs in a temporary copy,
//! never in this repository.

#![allow(
    dead_code,
    reason = "each integration test compiles this module on its own and uses only its part"
)]
#![expect(
    clippy::expect_used,
    reason = "test setup: a failed step should fail the check loudly"
)]

pub(crate) mod fake_openai;

use std::io::Write as _;
use std::path::Path;
use std::process::Command;
use std::sync::Once;

/// A throwaway `HOME`, under the build's `target` rather than the system's
/// temp folder: every sandboxed command may write the temp folder, and on
/// Linux, where Landlock cannot keep a path read-only inside a grant, lulu
/// refuses its sandbox while the Lulu home is there.
///
/// Above it stands [`EMPTY_PROJECT_CONFIG`]: lulu looks for a project's config
/// from its working folder up, and `target` is inside the developer's home in
/// an ordinary checkout, so a run in a throwaway home would otherwise read the
/// developer's own `~/.lulu/config.yaml` as a project's. It does not cover a
/// workspace a test makes in the system's temp folder, which Windows keeps
/// inside the user's home.
pub(crate) fn home_dir() -> tempfile::TempDir {
    static STOPPED: Once = Once::new();
    STOPPED.call_once(stop_the_project_search);
    tempfile::TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).expect("a home under target")
}

/// A project config that says nothing.
pub(crate) const EMPTY_PROJECT_CONFIG: &str = "{}\n";

/// Write [`EMPTY_PROJECT_CONFIG`] as the config of the folder the throwaway
/// homes are made in. Tests in many processes write it at once, so it is put
/// in place whole, and left alone once right: Windows can refuse to replace a
/// file another process has open.
fn stop_the_project_search() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(".lulu");
    std::fs::create_dir_all(&folder).expect("a .lulu folder under target");
    let config = folder.join("config.yaml");
    let in_place =
        || std::fs::read_to_string(&config).is_ok_and(|text| text == EMPTY_PROJECT_CONFIG);
    if in_place() {
        return;
    }
    let mut file = tempfile::NamedTempFile::new_in(&folder).expect("a file under target");
    file.write_all(EMPTY_PROJECT_CONFIG.as_bytes())
        .expect("write the empty project config");
    if let Err(refused) = file.persist(&config) {
        // Another process put it there first.
        assert!(in_place(), "{}: {}", config.display(), refused.error);
    }
}

/// The variables that make `home` the home of a child: `HOME`, which Unix
/// reads, and `USERPROFILE`, which Windows does.
pub(crate) fn home_env(home: &Path) -> [(&'static str, &Path); 2] {
    [("HOME", home), ("USERPROFILE", home)]
}

/// A workspace folder's name with a terminal control sequence in it, where the
/// platform allows one: Windows names no file with a control character.
pub(crate) const HOSTILE_REPOSITORY: &str = if cfg!(windows) {
    "repo[31mred"
} else {
    "repo\u{1b}[31mred"
};

/// A config file in its `.lulu` folder, as this platform's notices spell it.
pub(crate) const LULU_CONFIG: &str = if cfg!(windows) {
    r".lulu\config.yaml"
} else {
    ".lulu/config.yaml"
};

/// Copy `from` (a file or a directory, without build output) to `to`.
pub(crate) fn copy_tree(from: &Path, to: &Path) {
    if from.is_file() {
        std::fs::create_dir_all(to.parent().expect("a parent")).expect("create the parent");
        std::fs::copy(from, to).expect("copy a file");
        return;
    }
    std::fs::create_dir_all(to).expect("create a directory");
    for entry in std::fs::read_dir(from).expect("read a directory") {
        let entry = entry.expect("a directory entry");
        if entry.file_name() == "target" {
            continue;
        }
        copy_tree(&entry.path(), &to.join(entry.file_name()));
    }
}

/// A throwaway copy of the files git tracks in `repository`: exactly the
/// repository's content, without build output, `.git`, local session state
/// or agent worktrees.
pub(crate) fn tracked_workspace(repository: &Path) -> tempfile::TempDir {
    let listed = Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(["ls-files", "-z"])
        .output()
        .expect("run git ls-files");
    assert!(
        listed.status.success(),
        "git ls-files failed: {}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let workspace = tempfile::tempdir().expect("a temporary workspace");
    for path in listed.stdout.split(|byte| *byte == 0) {
        if path.is_empty() {
            continue;
        }
        let path = Path::new(std::str::from_utf8(path).expect("a UTF-8 tracked path"));
        let from = repository.join(path);
        // A tracked file deleted in the working tree has nothing to copy.
        if from.is_file() {
            copy_tree(&from, &workspace.path().join(path));
        }
    }
    workspace
}
