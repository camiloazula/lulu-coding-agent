//! What an install sweeps out of a folder, how a swap that did not end is
//! finished or undone, and the lock of a root.

use tempfile::TempDir;

use super::*;

/// The folder `name` in `root`, holding a file that says its name.
fn folder(root: &Path, name: &str) -> PathBuf {
    let dir = root.join(name);
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("note"), name).unwrap();
    dir
}

/// The names in `root`, sorted.
fn names(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_staging_folder_no_install_holds_is_swept_however_new() {
    let parent = TempDir::new().unwrap();
    let locks = TempDir::new().unwrap();
    let running = Staging::new(parent.path(), locks.path()).unwrap();
    // One whose lock nothing holds, and one that never had a lock.
    let abandoned = folder(parent.path(), ".install-1-2-0");
    std::fs::write(abandoned.join(HELD), "").unwrap();
    folder(parent.path(), ".install-3-4-0");
    folder(parent.path(), "kept");
    folder(parent.path(), ".lulu-data");

    let next = Staging::new(parent.path(), locks.path()).unwrap();
    let mut left = vec![
        ".lulu-data".to_owned(),
        "kept".to_owned(),
        running.dir.file_name().unwrap().to_string_lossy().into(),
        next.dir.file_name().unwrap().to_string_lossy().into(),
    ];
    left.sort();
    assert_eq!(names(parent.path()), left);
    let (made, other) = (running.dir.clone(), next.dir.clone());
    drop((running, next));
    assert!(!made.exists() && !other.exists());
}

#[cfg(unix)]
#[test]
fn a_staging_folder_is_its_owners_alone() {
    use std::os::unix::fs::PermissionsExt as _;

    let parent = TempDir::new().unwrap();
    let locks = TempDir::new().unwrap();
    let staging = Staging::new(parent.path(), locks.path()).unwrap();
    let mode = std::fs::metadata(&staging.dir)
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[cfg(unix)]
#[test]
fn nothing_is_swept_through_a_link() {
    let parent = TempDir::new().unwrap();
    let locks = TempDir::new().unwrap();
    let elsewhere = TempDir::new().unwrap();
    std::fs::write(elsewhere.path().join("precious"), "x").unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), parent.path().join(".install-1")).unwrap();
    let _staging = Staging::new(parent.path(), locks.path()).unwrap();
    assert!(elsewhere.path().join("precious").exists());
}

/// A crash between the two renames of a swap leaves the only copy aside: the
/// latest one comes back. A folder that was replaced goes.
#[test]
fn a_swap_that_did_not_end_is_finished_or_undone() {
    let root = TempDir::new().unwrap();
    let locks = TempDir::new().unwrap();
    // `lost-one` has nothing in its place, `kept` has its new folder.
    folder(root.path(), ".old-lost-one_100-9-0");
    folder(root.path(), ".old-lost-one_200-9-0");
    folder(root.path(), "kept");
    folder(root.path(), ".old-kept_100-9-1");
    folder(root.path(), ".gone-removed_100-9-2");
    // As an earlier lulu named it.
    folder(root.path(), ".old-before-it-77");

    tidy(root.path(), locks.path());
    assert_eq!(names(root.path()), ["before-it", "kept", "lost-one"]);
    let note = std::fs::read_to_string(root.path().join("lost-one/note")).unwrap();
    assert_eq!(note, ".old-lost-one_200-9-0");
}

#[test]
fn a_folder_moved_aside_stays_while_an_install_runs() {
    let root = TempDir::new().unwrap();
    let locks = TempDir::new().unwrap();
    let aside = folder(root.path(), ".old-kept_1-9-0");
    let running = InstallLock::take(locks.path(), root.path()).unwrap();
    tidy(root.path(), locks.path());
    forget_swaps(root.path(), locks.path(), "kept");
    assert!(aside.exists());
    assert!(!root.path().join("kept").exists());
    drop(running);
}

#[test]
fn a_removed_plugin_is_not_put_back() {
    let root = TempDir::new().unwrap();
    let locks = TempDir::new().unwrap();
    folder(root.path(), ".old-gone_1-9-0");
    folder(root.path(), ".old-gone-77");
    folder(root.path(), ".old-gone-too_1-9-0");
    forget_swaps(root.path(), locks.path(), "gone");
    assert_eq!(names(root.path()), [".old-gone-too_1-9-0"]);
}

/// An old folder an earlier update could not delete whole is in no later
/// one's way.
#[test]
fn a_swap_is_not_blocked_by_what_an_earlier_one_left() {
    let root = TempDir::new().unwrap();
    folder(root.path(), &format!(".old-alpha-{}", std::process::id()));
    let target = folder(root.path(), "alpha");
    let staged = folder(root.path(), "new");
    swap(root.path(), "alpha", &staged, &target).unwrap();
    assert_eq!(std::fs::read_to_string(target.join("note")).unwrap(), "new");
    let left = [
        format!(".old-alpha-{}", std::process::id()),
        "alpha".to_owned(),
    ];
    assert_eq!(names(root.path()), left);
}

#[test]
fn a_folder_on_another_file_system_is_copied() {
    let dir = TempDir::new().unwrap();
    let from = folder(dir.path(), "from");
    let to = dir.path().join("to");
    carry_with(&from, &to, |_, _| {
        Err(io::Error::from(io::ErrorKind::CrossesDevices))
    })
    .unwrap();
    assert_eq!(std::fs::read_to_string(to.join("note")).unwrap(), "from");

    let error = carry_with(&from, &dir.path().join("other"), |_, _| {
        Err(io::Error::from(io::ErrorKind::PermissionDenied))
    })
    .unwrap_err();
    assert!(matches!(error, InstallError::Place { .. }), "{error}");
}

#[test]
fn a_second_install_into_a_root_is_told_it_is_busy() {
    let root = TempDir::new().unwrap();
    let locks = TempDir::new().unwrap();
    let first = InstallLock::take(locks.path(), root.path()).unwrap();
    // Another spelling of the folder is the same root.
    let spelled = root.path().join(".");
    for folder in [root.path(), spelled.as_path()] {
        let error = InstallLock::take(locks.path(), folder).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!(
                "another install is running in {}: try again when it ends",
                folder.display()
            )
        );
    }
    let other = TempDir::new().unwrap();
    InstallLock::take(locks.path(), other.path()).unwrap();
    drop(first);
    InstallLock::take(locks.path(), root.path()).unwrap();
    assert!(lock_path(locks.path(), root.path(), "lock").is_file());
    // Nothing is written in the plugin root itself.
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn a_linked_lock_file_is_refused() {
    let root = TempDir::new().unwrap();
    let locks = TempDir::new().unwrap();
    let elsewhere = root.path().join("elsewhere");
    let lock = lock_path(locks.path(), root.path(), "lock");
    std::os::unix::fs::symlink(&elsewhere, lock).unwrap();
    assert!(matches!(
        InstallLock::take(locks.path(), root.path()),
        Err(InstallError::Lock { .. })
    ));
    assert!(!elsewhere.exists());
}
