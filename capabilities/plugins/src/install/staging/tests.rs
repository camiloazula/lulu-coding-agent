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

    let put_back = tidy(root.path(), locks.path());
    assert_eq!(put_back, ["before-it", "lost-one"]);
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
    let error = forget_swaps(root.path(), locks.path(), "kept").unwrap_err();
    assert!(matches!(error, InstallError::Busy { .. }), "{error}");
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
    forget_swaps(root.path(), locks.path(), "gone").unwrap();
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

/// The lock of a root is not taken by an install that only looks there, so it
/// keeps none waiting.
#[test]
fn a_root_with_nothing_to_tidy_is_not_locked() {
    let root = TempDir::new().unwrap();
    let locks = TempDir::new().unwrap();
    folder(root.path(), "kept");
    assert!(tidy(root.path(), locks.path()).is_empty());
    assert!(!lock_path(locks.path(), root.path(), "lock").exists());
}

/// A lock that is let go while it is waited for is taken: the first try is
/// made while it is held, and no other wait is needed to make it so.
#[tokio::test]
async fn a_lock_let_go_while_waited_for_is_taken() {
    let root = TempDir::new().unwrap();
    let locks = TempDir::new().unwrap();
    let held = InstallLock::take(locks.path(), root.path()).unwrap();
    let wait = Duration::from_secs(30);
    let (taken, ()) = tokio::join!(
        InstallLock::take_within(locks.path(), root.path(), wait),
        async { drop(held) }
    );
    taken.unwrap();
}

#[tokio::test]
async fn a_lock_held_past_the_wait_is_busy() {
    let root = TempDir::new().unwrap();
    let locks = TempDir::new().unwrap();
    let _held = InstallLock::take(locks.path(), root.path()).unwrap();
    let error = InstallLock::take_within(locks.path(), root.path(), Duration::from_millis(120))
        .await
        .unwrap_err();
    assert!(matches!(error, InstallError::Busy { .. }), "{error}");
}

/// A staging folder an install left, its lock file in it.
fn left(parent: &Path) -> PathBuf {
    let dir = folder(parent, ".install-1-2-0");
    std::fs::write(dir.join(HELD), "").unwrap();
    dir
}

/// Make `dir` look as if nothing changed in it for two days.
#[cfg(unix)]
fn age(dir: &Path) {
    let then = SystemTime::now() - 2 * UNTOLD_AGE;
    File::open(dir).unwrap().set_modified(then).unwrap();
}

/// What a lock on a file system without locks answers.
fn no_locks(_: &File) -> Result<(), TryLockError> {
    Err(TryLockError::Error(io::ErrorKind::Unsupported.into()))
}

#[test]
fn a_folder_whose_lock_cannot_be_tried_is_left() {
    let parent = TempDir::new().unwrap();
    let dir = left(parent.path());
    sweep_stages_with(parent.path(), no_locks);
    assert!(dir.exists());
}

#[cfg(unix)]
#[test]
fn a_folder_whose_lock_cannot_be_tried_is_swept_when_a_day_old() {
    let parent = TempDir::new().unwrap();
    let dir = left(parent.path());
    age(&dir);
    sweep_stages_with(parent.path(), no_locks);
    assert!(!dir.exists());

    // One that is held stays, however old.
    let dir = left(parent.path());
    age(&dir);
    sweep_stages_with(parent.path(), |_| Err(TryLockError::WouldBlock));
    assert!(dir.exists());
}

/// NFS locks a file for one process only when it is open for writing.
#[test]
fn a_lock_is_tried_on_a_file_open_for_writing() {
    use std::io::Write as _;

    let parent = TempDir::new().unwrap();
    let dir = left(parent.path());
    sweep_stages_with(parent.path(), |mut file| {
        file.write_all(b"x").map_err(TryLockError::Error)
    });
    assert!(!dir.exists(), "the file could not be written");
}

/// A project's file system without locks takes an install all the same: the
/// folder it lands in stands unlocked, and no other sweeps it while it is new.
#[test]
fn a_landing_folder_needs_no_lock() {
    let root = TempDir::new().unwrap();
    let locks = TempDir::new().unwrap();
    let unsupported = |_: &File| Err(io::Error::from(io::ErrorKind::Unsupported));
    let landing = Staging::landing_with(root.path(), locks.path(), unsupported).unwrap();
    assert!(landing.dir.is_dir());
    sweep_stages_with(root.path(), no_locks);
    assert!(landing.dir.is_dir());
    let dir = landing.dir.clone();
    drop(landing);
    assert!(!dir.exists());
    // A staging folder of lulu's home is still locked or not made.
    assert!(Staging::held_by(root.path(), locks.path(), unsupported).is_err());
}
