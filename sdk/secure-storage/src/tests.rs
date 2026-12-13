//! Private files: atomic writes, owner-only files, folders and locks, and write stamps.

#[cfg(unix)]
use super::{ensure_private_dir, open_private_append};
use super::{
    publish_stamped, read_stamped, read_stamped_with, write_private_atomic, FileStamp, UNIX_EPOCH,
};

#[test]
fn atomically_replaces_existing_content() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("private.json");
    write_private_atomic(&path, b"first").unwrap();
    write_private_atomic(&path, b"second").unwrap();
    assert_eq!(std::fs::read(path).unwrap(), b"second");
}

#[cfg(unix)]
#[test]
fn published_file_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("private.json");
    write_private_atomic(&path, b"secret").unwrap();
    let mode = std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

#[cfg(unix)]
#[test]
fn private_dir_is_created_owner_only_and_tightened_when_it_exists() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    let fresh = directory.path().join("state").join("logs");
    ensure_private_dir(&fresh).unwrap();
    let mode = std::fs::metadata(&fresh).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700, "fresh directory must be owner-only");

    // A directory an older build left world-readable is tightened on the
    // next call, not just created correctly the first time.
    let stale = directory.path().join("stale");
    std::fs::create_dir(&stale).unwrap();
    std::fs::set_permissions(&stale, std::fs::Permissions::from_mode(0o755)).unwrap();
    ensure_private_dir(&stale).unwrap();
    let mode = std::fs::metadata(&stale).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700, "existing directory must be tightened");
}

#[cfg(unix)]
#[test]
fn a_lock_file_is_created_owner_only_and_can_be_locked() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.yaml.lock");
    let file = super::open_private_lock(&path).unwrap();
    file.try_lock().unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    // A second handle on the same file sees it held.
    let other = super::open_private_lock(&path).unwrap();
    assert!(matches!(
        other.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
}

#[cfg(unix)]
#[test]
fn private_append_creates_and_tightens_owner_only_file() {
    use std::io::Write as _;
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("app.log");
    open_private_append(&path)
        .unwrap()
        .write_all(b"one\n")
        .unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "fresh log file must be owner-only");

    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    open_private_append(&path)
        .unwrap()
        .write_all(b"two\n")
        .unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "existing log file must be tightened");
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"one\ntwo\n",
        "append, not truncate"
    );
}

/// The stamp a write returns is the file it renamed into place, not
/// whatever another process put there an instant later: it comes from the
/// temporary, before the rename.
#[test]
fn the_stamp_of_a_write_is_taken_before_another_writer_can_replace_it() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("private.json");
    let mut ours_in_place = None;
    let returned = publish_stamped(&path, b"ours", || {
        ours_in_place = FileStamp::of_path(&path);
        write_private_atomic(&path, b"theirs").unwrap();
    })
    .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"theirs");
    assert!(returned.is_some());
    assert_eq!(returned, ours_in_place, "the stamp of our version");
    #[cfg(unix)]
    assert_ne!(returned, FileStamp::of_path(&path), "not the replacement's");
}

/// The stamp a read returns belongs to the text it read: the handle's, so a
/// replacement after the open changes neither.
#[test]
fn the_stamp_of_a_read_is_the_one_of_the_text_read() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("private.json");
    write_private_atomic(&path, b"first").unwrap();
    let first = FileStamp::of_path(&path).unwrap();
    let (text, stamp) = read_stamped_with(&path, || {
        write_private_atomic(&path, b"second").unwrap();
    })
    .unwrap();
    assert_eq!((text.as_str(), stamp), ("first", Some(first)));
    assert_eq!(read_stamped(&path).unwrap().0, "second");
    assert!(read_stamped(&directory.path().join("missing")).is_err());
}

/// An editor writes the file in place while it is being read: the stamp
/// taken before the read no longer describes the text, so the read is
/// repeated, and the second one is stable. A file that keeps changing gives
/// no stamp at all.
#[test]
fn a_file_changed_in_place_during_the_read_is_read_again() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("private.json");
    write_private_atomic(&path, b"first").unwrap();
    let edit = |text: &[u8], secs: u64| {
        std::fs::write(&path, text).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(secs))
            .unwrap();
    };
    edit(b"first", 100);

    let mut calls = 0;
    let (text, stamp) = read_stamped_with(&path, || {
        calls += 1;
        if calls == 1 {
            edit(b"second", 200);
        }
    })
    .unwrap();
    assert_eq!((text.as_str(), calls), ("second", 2));
    assert_eq!(stamp, FileStamp::of_path(&path));

    let mut seconds = 300;
    let (text, stamp) = read_stamped_with(&path, || {
        seconds += 100;
        edit(format!("edit {seconds}").as_bytes(), seconds);
    })
    .unwrap();
    assert!(text.starts_with("edit "));
    assert_eq!(stamp, None, "never the same twice");
}

/// Two atomic writes that land in one clock tick have equal modification
/// times and different inodes: the stamps tell them apart, the times do not.
#[cfg(unix)]
#[test]
fn a_stamp_tells_two_writes_of_one_tick_apart() {
    let tick = UNIX_EPOCH + std::time::Duration::from_secs(1_000);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("private.json");
    let mut stamps = Vec::new();
    for text in [&b"one"[..], &b"two"[..]] {
        write_private_atomic(&path, text).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(tick)
            .unwrap();
        stamps.push(FileStamp::of_path(&path).unwrap());
    }
    assert_eq!(stamps[0].modified(), stamps[1].modified());
    assert_ne!(stamps[0].inode(), stamps[1].inode());
    assert_ne!(stamps[0], stamps[1]);
}
