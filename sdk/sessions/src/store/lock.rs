//! A session's writer lock, `<id>.lock`: an exclusive OS lock (`File::try_lock`) that one
//! agent holds while it writes the session's turns, across every lulu
//! process. The OS lets it go when the process ends, so a crash leaves
//! nothing stale. The file stays when its holder lets go; it is removed with
//! its session, and by the prune when no log is beside it and nobody holds it.

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{is_valid_session_id, SessionError};

/// How often taking a lock opens the file again when the file it locked was
/// no longer the one at the path (removed, or replaced, under it).
const ATTEMPTS: usize = 3;

/// The writer lock of one session, held while a value of it lives. Clones
/// share the one lock: it is let go when the last is dropped.
#[derive(Debug, Clone)]
pub struct SessionLock {
    pub(super) id: String,
    pub(super) dir: PathBuf,
    file: Arc<File>,
}

impl SessionLock {
    /// The session it holds.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Whether `other` is this very lock (a clone of it), not one taken again.
    #[must_use]
    pub fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.file, &other.file)
    }
}

/// The writer lock's file, `<id>.lock` beside the log.
pub(super) fn lock_path_in(dir: &Path, session_id: &str) -> Result<PathBuf, SessionError> {
    if !is_valid_session_id(session_id) {
        return Err(SessionError::InvalidId(session_id.to_string()));
    }
    Ok(dir.join(format!("{session_id}.lock")))
}

/// Whether `name` is a writer lock's file, and of which id.
pub(super) fn lock_file_id(name: &str) -> Option<&str> {
    name.strip_suffix(".lock")
        .filter(|id| is_valid_session_id(id))
}

/// Whether the file `held` is still the one at `path`: a lock file removed
/// (its session deleted) under a process that was opening it is never
/// trusted.
pub(super) fn still_at(held: &File, path: &Path) -> std::io::Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let ours = held.metadata()?;
        match std::fs::symlink_metadata(path) {
            Ok(there) => Ok(there.dev() == ours.dev() && there.ino() == ours.ino()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }
    // Windows says which file a handle is, not a path's metadata: both are
    // opened and compared.
    #[cfg(windows)]
    {
        let ours = same_file::Handle::from_file(held.try_clone()?)?;
        match same_file::Handle::from_path(path) {
            Ok(there) => Ok(there == ours),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }
}

/// Lock the file `open` gives, checked to still be the one at `path`:
/// `None` when another holder has it (another process, or another handle of
/// this one). Waits up to `wait` for the holder to let go.
pub(super) fn take_opened(
    path: &Path,
    wait: Duration,
    open: impl Fn() -> std::io::Result<File>,
) -> std::io::Result<Option<File>> {
    let deadline = Instant::now() + wait;
    let mut attempts = 0;
    loop {
        let file = open()?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(error)) => return Err(error),
        }
        if still_at(&file, path)? {
            return Ok(Some(file));
        }
        attempts += 1;
        if attempts >= ATTEMPTS {
            return Ok(None);
        }
    }
}

/// Take the lock at `path` (making its file when missing) without waiting:
/// `None` when another holder has it.
pub(super) fn try_take(path: &Path) -> std::io::Result<Option<File>> {
    take_opened(path, Duration::ZERO, || {
        secure_storage::open_private_lock(path)
    })
}

/// What probing a session's lock without making its file found.
pub(super) enum Probe {
    /// No lock file: nobody holds the session.
    NoFile,
    /// Another holder has it.
    Held,
    /// Taken, until the file is dropped.
    Taken(File),
}

/// Take the lock at `path` without waiting and without making its file: the
/// prune asks this, and leaves no lock file where none was.
pub(super) fn probe(path: &Path) -> std::io::Result<Probe> {
    let opened = take_opened(path, Duration::ZERO, || {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
    });
    match opened {
        Ok(Some(file)) => Ok(Probe::Taken(file)),
        Ok(None) => Ok(Probe::Held),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Probe::NoFile),
        Err(error) => Err(error),
    }
}

/// The writer lock of the session `session_id` in `dir`, off the reactor,
/// waiting up to `wait` for another holder to let go (a delete waits so that
/// a save an agent is finishing as it stops settles first). `None` when it is
/// still held.
pub(super) async fn take(
    dir: &Path,
    session_id: &str,
    wait: Duration,
) -> Result<Option<SessionLock>, SessionError> {
    let path = lock_path_in(dir, session_id)?;
    let taken = tokio::task::spawn_blocking(move || {
        take_opened(&path, wait, || secure_storage::open_private_lock(&path))
    })
    .await
    .map_err(std::io::Error::other)??;
    Ok(taken.map(|file| SessionLock {
        id: session_id.to_string(),
        dir: dir.to_path_buf(),
        file: Arc::new(file),
    }))
}
