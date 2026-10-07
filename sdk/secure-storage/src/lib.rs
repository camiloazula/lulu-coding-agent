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
    let temporary = unique_temporary_path(path);
    let result = write_private(&temporary, bytes).and_then(|()| std::fs::rename(&temporary, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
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
    file.write_all(bytes)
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
    use super::{ensure_private_dir, open_private_append, write_private_atomic};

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
}
