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
mod tests;
