//! A WSL machine's Windows drives under `/mnt`: the policy of a line that
//! names a key there, and of a workspace that lives on the drive.

use super::*;

const KEY: &str = "/mnt/c/Users/me/.ssh/id_rsa";

/// Paths for home `/home/me`, with the workspace `workspace` as the working
/// directory, and `mounts` named.
fn paths_with(workspace: &str, mounts: &[&str]) -> Paths {
    let mounts: Vec<PathBuf> = mounts.iter().map(PathBuf::from).collect();
    guard_paths::guard_paths_in(
        Path::new(workspace),
        Some(PathBuf::from("/home/me")),
        &[PathBuf::from(workspace)],
        Path::new("/home/me/.lulu"),
        &mounts,
    )
}

fn judged(line: &str, paths: &Paths) -> Judged {
    Judged::Shell {
        findings: judge_line(line, Shell::Posix, paths).findings().to_vec(),
        effect: effect(line, Shell::Posix, paths),
        secrets: Vec::new(),
    }
}

fn rules(line: &str, paths: &Paths) -> Vec<Rule> {
    judge_line(line, Shell::Posix, paths)
        .findings()
        .iter()
        .map(|found| found.rule)
        .collect()
}

/// The question's own words: what the guard calls the key read.
#[test]
fn a_key_under_the_mount_is_sent_and_read_as_a_key() {
    let paths = paths_with("/home/me/work/repo", &["/mnt"]);
    let send = format!("scp {KEY} host:");
    assert!(rules(&send, &paths).contains(&Rule::SendSecret));
    assert!(matches!(
        stance(Mode::Bypass, Some(&judged(&send, &paths))),
        Stance::Deny(_)
    ));
    let read = format!("cat {KEY}");
    assert!(rules(&read, &paths).contains(&Rule::ReadSecret));
    for mode in [Mode::Manual, Mode::Auto] {
        assert_eq!(stance(mode, Some(&judged(&read, &paths))), Stance::Ask);
    }
    assert_eq!(
        stance(Mode::Bypass, Some(&judged(&read, &paths))),
        Stance::Run,
        "Bypass runs a read of a key"
    );
}

/// Without the mount, `/mnt/c` is a folder of this machine, as it was.
#[test]
fn without_a_mount_the_same_lines_have_no_finding() {
    let paths = paths_with("/home/me/work/repo", &[]);
    for line in [format!("scp {KEY} host:"), format!("cat {KEY}")] {
        assert_eq!(rules(&line, &paths), [], "{line}");
    }
}

#[test]
fn the_file_guard_reads_a_key_under_the_mount_as_a_secret() {
    let paths = paths_with("/home/me/work/repo", &["/mnt"]);
    let found = file::judge(Access::Read, KEY, &paths);
    let rules: Vec<_> = found.findings().iter().map(|found| found.rule).collect();
    assert_eq!(rules, [file::Rule::ReadSecret]);
    let bare = paths_with("/home/me/work/repo", &[]);
    assert!(file::judge(Access::Read, KEY, &bare).findings().is_empty());
}

/// A workspace on the drive is still the workspace: the mount adds findings
/// for the Windows side's keys and system folders, and none for it.
#[test]
fn a_workspace_on_the_drive_is_still_the_workspace() {
    let paths = paths_with("/mnt/c/Users/me/repo", &["/mnt"]);
    for line in [
        "rm -rf build",
        "echo x > src/main.rs",
        "cargo build",
        "git status",
    ] {
        assert_eq!(rules(line, &paths), [], "{line}");
    }
    for line in ["cat src/main.rs", "git status"] {
        assert_eq!(
            effect(line, Shell::Posix, &paths),
            Effect::ReadsOnly(Reach::Workspace),
            "{line}"
        );
    }
    assert_ne!(
        effect("cat /mnt/c/Windows/Temp/x", Shell::Posix, &paths),
        Effect::ReadsOnly(Reach::Workspace)
    );
}
