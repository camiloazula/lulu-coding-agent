use std::path::{Path, PathBuf};

use milo_guards::shell::{judge, Shell};

use super::*;
use crate::guard_paths::{guard_paths_in, GIT_BASH_MOUNTS};

/// A Windows machine whose profile is `C:\Users\me`, with `variables` set.
fn paths_with(variables: &[(&str, &str)]) -> Paths {
    let workspace = PathBuf::from(r"C:\Users\me\repo");
    let paths = guard_paths_in(
        &workspace,
        Some(PathBuf::from(r"C:\Users\me")),
        std::slice::from_ref(&workspace),
        Path::new(r"C:\Users\me\.lulu"),
        &GIT_BASH_MOUNTS.map(PathBuf::from),
    );
    with_other_homes(paths, |name| {
        variables
            .iter()
            .find(|(set, _)| *set == name)
            .map(|(_, value)| OsString::from(value))
    })
}

fn reasons(line: &str, shell: Shell, paths: &Paths) -> Vec<String> {
    judge(line, shell, paths)
        .findings()
        .iter()
        .map(|found| found.reason.clone())
        .collect()
}

#[test]
fn the_keys_of_another_home_are_keys_however_they_are_spelled() {
    let paths = paths_with(&[
        ("HOMEDRIVE", "H:"),
        ("HOMEPATH", r"\"),
        ("HOME", r"D:\homes\me"),
    ]);
    for (line, shell) in [
        ("cat /h/.ssh/id_rsa", Shell::Posix),
        ("cat H:/.SSH./id_rsa", Shell::Posix),
        (r"type H:\.ssh\id_rsa", Shell::Cmd),
        (r"Get-Content H:\.ssh\id_rsa", Shell::PowerShell),
    ] {
        assert_eq!(
            reasons(line, shell, &paths),
            ["reads your SSH keys"],
            "{line}"
        );
    }
    assert_eq!(
        reasons("cat /d/homes/me/.aws/credentials", Shell::Posix, &paths),
        ["reads your AWS credentials"]
    );
}

/// The profile folder spelled another way is the home the guards know, and
/// half a `HOMEDRIVE` pair or a relative `HOME` names no folder.
#[test]
fn no_other_home_is_named_without_one() {
    for variables in [
        &[
            ("HOMEDRIVE", "c:"),
            ("HOMEPATH", r"\Users\Me\"),
            ("HOME", "C:/Users/me"),
        ][..],
        &[("HOMEDRIVE", "H:"), ("HOME", "me")],
        &[("HOMEPATH", r"\Users\other"), ("HOME", "")],
        &[],
    ] {
        assert!(paths_with(variables).secrets.is_empty(), "{variables:?}");
    }
}
