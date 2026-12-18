use super::*;

fn cwd() -> PathBuf {
    PathBuf::from("/work/repo")
}

/// `--home` beats `LULU_HOME`, which beats the default (`None`); an empty
/// variable is unset.
#[test]
fn the_flag_wins_over_the_environment_and_empty_means_unset() {
    let env = || Some(OsString::from("/from/env"));
    assert_eq!(
        requested(Some(Path::new("/from/flag")), env(), &cwd()).unwrap(),
        Some(PathBuf::from("/from/flag"))
    );
    assert_eq!(
        requested(None, env(), &cwd()).unwrap(),
        Some(PathBuf::from("/from/env"))
    );
    assert_eq!(
        requested(None, Some(OsString::new()), &cwd()).unwrap(),
        None
    );
    assert_eq!(requested(None, None, &cwd()).unwrap(), None);
    assert!(requested(Some(Path::new("")), env(), &cwd()).is_err());
}

/// A relative path starts at the working directory; `.` and `..` fold; the
/// path need not exist.
#[test]
fn relative_paths_are_made_absolute_against_the_working_directory() {
    assert_eq!(
        requested(Some(Path::new("sandbox/./lulu")), None, &cwd()).unwrap(),
        Some(PathBuf::from("/work/repo/sandbox/lulu"))
    );
    assert_eq!(
        requested(None, Some(OsString::from("../elsewhere")), &cwd()).unwrap(),
        Some(PathBuf::from("/work/elsewhere"))
    );
}

/// The home is created owner-only when it is missing, found when it is there,
/// and refused with a clear message when it is a file.
#[test]
fn the_home_is_created_or_refused_with_a_message() {
    let parent = tempfile::tempdir().unwrap();
    let fresh = parent.path().join("a/b/lulu-home");
    prepare(&fresh).expect("a missing home is created");
    assert!(fresh.is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&fresh).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "owner-only: {mode:o}");
    }
    prepare(&fresh).expect("an existing home is fine");

    let file = parent.path().join("a-file");
    std::fs::write(&file, "x").unwrap();
    let error = prepare(&file).unwrap_err();
    assert!(error.to_string().contains("is not a directory"), "{error}");
    let under_file = file.join("home");
    assert!(
        prepare(&under_file).is_err(),
        "cannot be created under a file"
    );
}
