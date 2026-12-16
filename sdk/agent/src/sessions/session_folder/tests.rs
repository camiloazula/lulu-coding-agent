use super::*;

/// A folder that is there, and one inside it that is not.
fn folders() -> (tempfile::TempDir, PathBuf) {
    let saved = tempfile::tempdir().unwrap();
    let gone = saved.path().join("gone");
    (saved, gone)
}

#[test]
fn a_saved_folder_is_there_gone_or_unrecorded() {
    let (saved, gone) = folders();
    let cwd = saved.path().to_string_lossy();
    assert_eq!(
        saved_folder(&cwd),
        SavedFolder::There(saved.path().to_path_buf())
    );
    assert_eq!(
        saved_folder(&gone.to_string_lossy()),
        SavedFolder::Gone(gone.clone())
    );
    assert_eq!(
        saved_folder(""),
        SavedFolder::Unrecorded,
        "a log that names none"
    );
    assert_eq!(
        saved_folder("work"),
        SavedFolder::Unrecorded,
        "a relative one"
    );
    // A file where the folder was is no folder to run in.
    std::fs::write(&gone, "").unwrap();
    assert_eq!(
        saved_folder(&gone.to_string_lossy()),
        SavedFolder::Gone(gone)
    );
}

#[test]
fn a_start_runs_the_session_in_its_own_folder_and_says_so_when_that_is_elsewhere() {
    let (saved, _) = folders();
    let here = tempfile::tempdir().unwrap();
    let cwd = saved.path().to_string_lossy();

    let moved = start("s1", &cwd, here.path()).unwrap();
    assert_eq!(moved.folder, saved.path());
    assert_eq!(
        moved.notice.as_deref(),
        Some(format!("Session s1 runs in {cwd}, the folder it was saved in.").as_str())
    );

    let stayed = start("s1", &cwd, saved.path()).unwrap();
    assert_eq!(stayed.folder, saved.path());
    assert_eq!(stayed.notice, None, "nothing to say where it was started");
}

#[test]
fn a_start_in_a_folder_that_is_gone_is_refused_and_names_it() {
    let (_saved, gone) = folders();
    let here = tempfile::tempdir().unwrap();
    let refused = start("s1", &gone.to_string_lossy(), here.path())
        .unwrap_err()
        .to_string();
    assert_eq!(
        refused,
        format!(
            "Session s1 was saved in {}, which is not there any more; a saved session runs \
             only in the folder it was saved in.",
            gone.display()
        )
    );
}

#[test]
fn a_session_with_no_saved_folder_runs_here_and_says_so() {
    let here = tempfile::tempdir().unwrap();
    let words = format!(
        "Session s1 has no saved folder; it runs here, in {}.",
        here.path().display()
    );
    let start = start("s1", "", here.path()).unwrap();
    assert_eq!(start.folder, here.path());
    assert_eq!(start.notice.as_deref(), Some(words.as_str()));
    assert_eq!(load_here("s1", "", here.path()).unwrap(), Some(words));
}

#[test]
fn an_agent_loads_a_session_saved_in_its_folder_and_refuses_one_saved_elsewhere() {
    let (saved, gone) = folders();
    let here = tempfile::tempdir().unwrap();
    let cwd = saved.path().to_string_lossy();

    assert_eq!(load_here("s1", &cwd, saved.path()).unwrap(), None);
    // The same folder by another name (a trailing `.`) is the same folder.
    assert_eq!(
        load_here("s1", &cwd, &saved.path().join(".")).unwrap(),
        None
    );
    assert_eq!(
        load_here("s1", &cwd, here.path()).unwrap_err().to_string(),
        format!(
            "Session s1 was saved in {cwd} and runs there, not in {}. Open it with lulu \
             --session s1.",
            here.path().display()
        )
    );
    assert_eq!(
        load_here("s1", &gone.to_string_lossy(), here.path())
            .unwrap_err()
            .to_string(),
        super::gone("s1", gone.clone()).to_string()
    );
}

#[test]
fn a_session_saved_in_a_worktree_runs_in_the_worktree_not_its_workspace() {
    let workspace = tempfile::tempdir().unwrap();
    let tree = workspace.path().join(".lulu/worktrees/ab12cd34");
    std::fs::create_dir_all(&tree).unwrap();
    let cwd = tree.to_string_lossy();

    let start = start("s1", &cwd, workspace.path()).unwrap();
    assert_eq!(start.folder, tree);
    assert!(start.notice.is_some(), "it moved from the workspace");
    assert!(load_here("s1", &cwd, workspace.path()).is_err());
    assert_eq!(load_here("s1", &cwd, &tree).unwrap(), None);

    // A worktree removed since is gone, like any folder.
    std::fs::remove_dir_all(&tree).unwrap();
    assert!(super::start("s1", &cwd, workspace.path()).is_err());
}
