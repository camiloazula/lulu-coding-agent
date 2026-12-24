use super::*;

/// The workspace is kept in both spellings and the working directory in
/// the file system's: a path written either way is inside it.
#[test]
fn paths_spell_the_workspace_both_ways() {
    let root = std::env::temp_dir();
    let canonical_root = canonical(&root);
    let paths = guard_paths_in(
        &root,
        None,
        std::slice::from_ref(&root),
        Path::new("/nowhere/.lulu"),
        &[],
    );
    assert_eq!(paths.cwd, canonical_root);
    assert!(paths.workspaces.contains(&root));
    assert!(paths.workspaces.contains(&canonical_root));
    assert_eq!(paths.home, PathBuf::from("/"), "no home: the disk's root");
}

/// The mounts the caller names are the ones the paths hold.
#[test]
fn paths_hold_the_drive_mounts_named() {
    let mounted = guard_paths_in(
        Path::new("/w"),
        None,
        &[PathBuf::from("/w")],
        Path::new("/l"),
        &[PathBuf::from("/mnt")],
    );
    assert_eq!(mounted.drive_mounts, [PathBuf::from("/mnt")]);
    let bare = guard_paths_in(
        Path::new("/w"),
        None,
        &[PathBuf::from("/w")],
        Path::new("/l"),
        &[],
    );
    assert!(bare.drive_mounts.is_empty());
}

/// Windows spellings, which need no disk: with Git Bash's mounts a key spelled
/// by its drive is the key.
#[test]
fn git_bash_mounts_place_a_drive_path_under_the_windows_home() {
    let workspace = PathBuf::from(r"C:\Users\me\repo");
    let paths = guard_paths_in(
        &workspace,
        Some(PathBuf::from(r"C:\Users\me")),
        std::slice::from_ref(&workspace),
        Path::new(r"C:\Users\me\.lulu"),
        &GIT_BASH_MOUNTS.map(PathBuf::from),
    );
    for line in ["cat /c/Users/me/.ssh/id_rsa", "cat C:/Users/me/.ssh/id_rsa"] {
        let found = milo_guards::shell::judge(line, Shell::Posix, &paths);
        assert!(!found.findings().is_empty(), "{line}");
    }
}

/// The line is read with the grammar of the shell that runs it: bash here, and
/// Git's `bash.exe` on Windows.
#[test]
fn a_line_is_read_as_posix_where_bash_runs_it() {
    assert_eq!(line_shell(), Shell::Posix);
}

/// The paths a tool builds from the workspace alone hold the mounts the
/// machine has, whichever machine this is.
#[test]
fn workspace_paths_hold_the_machine_drive_mounts() {
    let paths = workspace_guard_paths(&[]);
    assert_eq!(paths.drive_mounts, machine_drive_mounts());
}

#[test]
fn a_refusal_never_echoes_a_password_or_a_query() {
    assert_eq!(
        shown_address("https://me:hunter2@example.com/a?token=abc#frag"),
        "https://example.com/a"
    );
    assert_eq!(
        shown_address("http://[::1"),
        "an address that could not be read"
    );
}

#[test]
fn findings_read_as_one_line() {
    let paths = guard_paths_in(
        Path::new("/w"),
        None,
        &[PathBuf::from("/w")],
        Path::new("/l"),
        &[],
    );
    let found = judge_address("https://me:hunter2@127.0.0.1/", &paths);
    let line = describe_findings(&found);
    assert!(line.contains("127.0.0.1"), "{line}");
    assert!(!line.contains("hunter2"), "{line}");
    assert!(judge_address("https://example.com/", &paths).is_empty());
    // The guard keeps a query in its target; a refusal leaves it out.
    let found = judge_address("https://me:pw@example.com/a?token=s3cret#frag", &paths);
    let line = describe_findings(&found);
    assert!(line.contains("example.com/a"), "{line}");
    assert!(!line.contains("s3cret") && !line.contains("frag"), "{line}");
}

/// Both ways of building the gate's `Paths` from this machine name the keys of
/// the homes its environment gives. The test runs itself again with that
/// environment, so its own is not changed.
#[test]
fn the_machines_paths_name_the_keys_of_another_home() {
    const CHILD: &str = "LULU_TEST_OTHER_HOME";
    if std::env::var_os(CHILD).is_some() {
        let workspace = std::env::temp_dir();
        let mut ctx = CapabilityContext::detached();
        ctx.session.workspace_dirs = std::sync::Arc::from(vec![workspace.clone()]);
        for paths in [guard_paths(&ctx), workspace_guard_paths(&[workspace])] {
            let named = paths
                .secrets
                .iter()
                .any(|secret| secret.path == Path::new("H:/.ssh"));
            assert!(named, "{:?}", paths.secrets);
        }
        return;
    }
    let name = "guard_paths::tests::the_machines_paths_name_the_keys_of_another_home";
    let output = std::process::Command::new(std::env::current_exe().expect("this test binary"))
        .args(["--exact", name])
        .env(CHILD, "1")
        .env("HOMEDRIVE", "H:")
        .env("HOMEPATH", r"\")
        .output()
        .expect("the test runs again");
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && said.contains("1 passed"),
        "{said}"
    );
}
