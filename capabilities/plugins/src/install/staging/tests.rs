//! What an install sweeps out of a plugin root, and the lock of a root.

use std::fs::File;

use tempfile::TempDir;

use super::*;

/// The folder `name` in `root`, last changed `age` ago.
#[cfg(unix)]
fn folder(root: &Path, name: &str, age: Duration) -> PathBuf {
    let dir = root.join(name);
    std::fs::create_dir(&dir).unwrap();
    File::open(&dir)
        .unwrap()
        .set_modified(SystemTime::now() - age)
        .unwrap();
    dir
}

// Unix: a folder's modification time is set through a handle opened to read.
#[cfg(unix)]
#[test]
fn a_staging_folder_sweeps_what_a_day_old_run_left() {
    let root = TempDir::new().unwrap();
    let two_days = Duration::from_hours(48);
    let stale = folder(root.path(), ".install-1-2-0", two_days);
    let fresh = folder(root.path(), ".install-3-4-0", Duration::from_mins(1));
    std::fs::create_dir(root.path().join("kept")).unwrap();
    let replaced = folder(root.path(), ".old-kept-9", two_days);
    // The swap of this one did not finish: it is the only copy there is.
    let only_copy = folder(root.path(), ".old-lost-9", two_days);
    let other = folder(root.path(), ".lulu-data", two_days);

    let locks = TempDir::new().unwrap();
    let staging = Staging::new(root.path(), locks.path()).unwrap();
    assert!(!stale.exists());
    assert!(!replaced.exists());
    for dir in [&fresh, &only_copy, &other, &staging.dir] {
        assert!(dir.exists(), "{}", dir.display());
    }
    let made = staging.dir.clone();
    drop(staging);
    assert!(!made.exists());
}

#[cfg(unix)]
#[test]
fn a_folder_moved_aside_stays_while_an_install_runs() {
    let root = TempDir::new().unwrap();
    let locks = TempDir::new().unwrap();
    std::fs::create_dir(root.path().join("kept")).unwrap();
    let two_days = Duration::from_hours(48);
    let aside = folder(root.path(), ".old-kept-9", two_days);
    let running = InstallLock::take(locks.path(), root.path()).unwrap();
    let _staging = Staging::new(root.path(), locks.path()).unwrap();
    assert!(aside.exists());
    drop(running);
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
    assert!(lock_path(locks.path(), root.path()).is_file());
    // Nothing is written in the plugin root itself.
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn a_linked_lock_file_is_refused() {
    let root = TempDir::new().unwrap();
    let locks = TempDir::new().unwrap();
    let elsewhere = root.path().join("elsewhere");
    std::os::unix::fs::symlink(&elsewhere, lock_path(locks.path(), root.path())).unwrap();
    assert!(matches!(
        InstallLock::take(locks.path(), root.path()),
        Err(InstallError::Lock { .. })
    ));
    assert!(!elsewhere.exists());
}
