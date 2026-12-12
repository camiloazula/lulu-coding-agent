//! Small, dependency-free persistence primitives for private user data.
//!
//! Both configuration and session transcripts contain secrets. This crate is
//! their shared lower-level owner so atomic publish and Unix creation modes
//! cannot drift between the two storage paths.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Write `bytes` to a fresh owner-private sibling and atomically rename it over
/// `path`. On Unix, mode `0600` is applied at creation, so sensitive content is
/// never briefly exposed through an umask-default temporary file.
pub fn write_private_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_private_atomic_stamped(path, bytes).map(|_| ())
}

/// [`write_private_atomic`] that also says which version of the file it left:
/// the stamp of the new file taken from the temporary before it is renamed over
/// `path`, so a write by another process an instant after the rename is not
/// taken for this one (a stat of `path` afterwards could not tell them apart).
/// `None` when the platform would not say.
pub fn write_private_atomic_stamped(
    path: &Path,
    bytes: &[u8],
) -> std::io::Result<Option<FileStamp>> {
    publish_stamped(path, bytes, || ())
}

/// The body of [`write_private_atomic_stamped`], with `after_rename` run once
/// the file is in place (a test replaces it there, as another process would).
fn publish_stamped(
    path: &Path,
    bytes: &[u8],
    after_rename: impl FnOnce(),
) -> std::io::Result<Option<FileStamp>> {
    let temporary = unique_temporary_path(path);
    let result = write_private(&temporary, bytes).and_then(|stamp| {
        std::fs::rename(&temporary, path)?;
        Ok(stamp)
    });
    match result {
        Ok(stamp) => {
            after_rename();
            Ok(stamp)
        }
        Err(error) => {
            let _ = std::fs::remove_file(&temporary);
            Err(error)
        }
    }
}

/// Read the file at `path` as text together with the stamp of the very file
/// that was read: taken from the open handle, so a replacement between the
/// stamp and the read (a stat of `path`, then a read of it) cannot give the text
/// of one version the stamp of another. A writer that changes the file in place
/// (an editor) can still write between the stamp and the end of the read, so the
/// handle is stamped again after the read and the read repeated (a few times)
/// when the stamp moved. `None` for the stamp: the file kept changing while it
/// was read, and the text is of no version in particular. (A change within one
/// clock tick of the same file is out of reach of a stamp.)
pub fn read_stamped(path: &Path) -> std::io::Result<(String, Option<FileStamp>)> {
    read_stamped_with(path, || ())
}

/// How often a read that is changed under it is repeated.
const READ_ATTEMPTS: usize = 3;

/// The body of [`read_stamped`], with `between` run once the file is open and
/// stamped, before it is read (a test changes it there, as another process
/// would).
fn read_stamped_with(
    path: &Path,
    mut between: impl FnMut(),
) -> std::io::Result<(String, Option<FileStamp>)> {
    use std::io::Read;
    let mut text = String::new();
    for _ in 0..READ_ATTEMPTS {
        let mut file = std::fs::File::open(path)?;
        let before = FileStamp::of_metadata(&file.metadata()?);
        between();
        text.clear();
        file.read_to_string(&mut text)?;
        if FileStamp::of_metadata(&file.metadata()?) == before {
            return Ok((text, Some(before)));
        }
    }
    Ok((text, None))
}

/// One version of a file, as far as the file system says: when it was last
/// modified and, on Unix, which inode it is. Every atomic write
/// ([`write_private_atomic`]) puts a new inode in place, so two writes in one
/// clock tick still tell apart, which their modification times alone do not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileStamp {
    modified: Option<SystemTime>,
    inode: Option<u64>,
}

impl FileStamp {
    /// A stamp of the given parts (what a test fixes, or a platform's own).
    #[must_use]
    pub const fn new(modified: Option<SystemTime>, inode: Option<u64>) -> Self {
        Self { modified, inode }
    }

    /// The stamp of what `metadata` describes.
    #[must_use]
    pub fn of_metadata(metadata: &std::fs::Metadata) -> Self {
        #[cfg(unix)]
        let inode = {
            use std::os::unix::fs::MetadataExt;
            Some(metadata.ino())
        };
        #[cfg(not(unix))]
        let inode = None;
        Self {
            modified: metadata.modified().ok(),
            inode,
        }
    }

    /// The stamp of the file at `path` now, `None` when it cannot be read (no
    /// such file, no permission).
    #[must_use]
    pub fn of_path(path: &Path) -> Option<Self> {
        std::fs::metadata(path)
            .ok()
            .map(|metadata| Self::of_metadata(&metadata))
    }

    /// When the file was last modified, if the platform says.
    #[must_use]
    pub const fn modified(&self) -> Option<SystemTime> {
        self.modified
    }

    /// The file's inode, where the platform has one.
    #[must_use]
    pub const fn inode(&self) -> Option<u64> {
        self.inode
    }
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<Option<FileStamp>> {
    #[cfg(unix)]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?
    };
    #[cfg(not(unix))]
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(bytes)?;
    Ok(file.metadata().ok().map(|m| FileStamp::of_metadata(&m)))
}

/// Create `path` (and any missing parents) as an owner-private directory.
///
/// On Unix the directory is created with mode `0700` and an already-existing
/// `path` is tightened to `0700` on every call, so a directory made by an
/// older build (umask default `0755`) is retroactively locked down, not just a
/// freshly created one. Only the final component is tightened: parents such
/// as `$HOME` are not lulu's to change.
///
/// On non-Unix targets this is plain `create_dir_all`: there are no POSIX
/// mode bits to set, and the user profile's ACL is the boundary instead.
pub fn ensure_private_dir(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(path)
    }
}

/// Open `path` for appending, creating it owner-private (`0600`) if missing.
///
/// On Unix the mode is applied at creation, and an existing file is tightened
/// to `0600` after the open so a file left `0644` by an older build is fixed
/// the next time it is written. On non-Unix targets this is a plain
/// create-or-append open; see [`ensure_private_dir`] for why.
pub fn open_private_append(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(0o600);
        let file = options.open(path)?;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        Ok(file)
    }
    #[cfg(not(unix))]
    {
        options.open(path)
    }
}

/// Open `path` read and write, creating it owner-private (`0600`) if missing, for
/// a lock file: a file lock needs the handle open for reading or writing (a
/// Windows `LockFileEx` refuses an append-only one). The content is never used.
/// On non-Unix targets the mode is the platform's; see [`ensure_private_dir`].
pub fn open_private_lock(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn unique_temporary_path(path: &Path) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let process = std::process::id();
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("data");
    path.with_extension(format!("{extension}.{process}-{nanos}-{sequence}.tmp"))
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::{ensure_private_dir, open_private_append};
    use super::{
        publish_stamped, read_stamped, read_stamped_with, write_private_atomic, FileStamp,
        UNIX_EPOCH,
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
}
