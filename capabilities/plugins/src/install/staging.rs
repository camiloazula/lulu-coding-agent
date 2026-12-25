//! The folders an install works in: the staging folder, the lock that keeps
//! two installs into one plugin root apart, and the swap of a plugin for its
//! new folder.

use std::fs::TryLockError;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use super::InstallError;
use crate::record_file;

/// How old a folder an install left must be before it is swept.
const LEFT_BEHIND: Duration = Duration::from_hours(24);
/// What a staging folder's name starts with.
const STAGING_PREFIX: &str = ".install-";
/// What the folder of a plugin being replaced is renamed to starts with.
const ASIDE_PREFIX: &str = ".old-";

/// Tells two staging folders of one process apart.
static STAGED: AtomicU64 = AtomicU64::new(0);

/// A folder an install makes inside the plugin root and removes when it is
/// dropped.
#[derive(Debug)]
pub(super) struct Staging {
    pub(super) dir: PathBuf,
}

impl Staging {
    /// A fresh staging folder in `root`, after the ones an earlier run left
    /// there are swept. `locks` is where the root's lock is kept.
    pub(super) fn new(root: &Path, locks: &Path) -> Result<Self, InstallError> {
        sweep(root, locks);
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.subsec_nanos());
        let at = STAGED.fetch_add(1, Ordering::Relaxed);
        let dir = root.join(format!(
            "{STAGING_PREFIX}{}-{nanos}-{at}",
            std::process::id()
        ));
        std::fs::create_dir(&dir).map_err(|error| InstallError::Staging {
            root: root.to_path_buf(),
            error,
        })?;
        Ok(Self { dir })
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Remove the staging folders and the folders moved aside that a run which did
/// not end left in `root`, once they are a day old.
///
/// A folder moved aside may be a running swap's, or the only copy of a plugin
/// a swap did not finish: it goes only under the lock, and only when its
/// plugin is in its place.
fn sweep(root: &Path, locks: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let mut lock = None;
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        if !is_old_folder(&path) {
            continue;
        }
        if name.starts_with(STAGING_PREFIX) {
            let _ = std::fs::remove_dir_all(&path);
        } else if let Some((plugin, _)) = name
            .strip_prefix(ASIDE_PREFIX)
            .and_then(|rest| rest.rsplit_once('-'))
        {
            let held = lock.get_or_insert_with(|| InstallLock::take(locks, root).ok());
            if held.is_some() && root.join(plugin).is_dir() {
                let _ = std::fs::remove_dir_all(&path);
            }
        }
    }
}

/// Whether `path` is a real folder last changed more than a day ago.
fn is_old_folder(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|metadata| {
        metadata.is_dir()
            && metadata
                .modified()
                .ok()
                .and_then(|at| at.elapsed().ok())
                .is_some_and(|age| age > LEFT_BEHIND)
    })
}

/// The lock file of `root` in `locks`, named by the folder it guards, so that
/// two spellings of one folder take one lock. It is never removed, only
/// unlocked. It is kept out of the root: a project's root is in the user's
/// repository.
fn lock_path(locks: &Path, root: &Path) -> PathBuf {
    let folder = dunce::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    locks.join(record_file::hashed_name(
        folder.as_os_str().as_encoded_bytes(),
        "lock",
    ))
}

/// The one install that may change a plugin root, while this is held.
#[derive(Debug)]
pub(super) struct InstallLock {
    _file: std::fs::File,
}

impl InstallLock {
    /// Take the lock of `root`, kept in `locks`, without waiting.
    pub(super) fn take(locks: &Path, root: &Path) -> Result<Self, InstallError> {
        let path = lock_path(locks, root);
        let cannot = |error| InstallError::Lock {
            path: path.clone(),
            error,
        };
        secure_storage::ensure_private_dir(locks).map_err(cannot)?;
        // A link left there would have lulu make a file wherever it points.
        if std::fs::symlink_metadata(&path).is_ok_and(|metadata| !metadata.is_file()) {
            return Err(cannot(std::io::Error::other("it is not a file")));
        }
        let file = secure_storage::open_private_lock(&path).map_err(cannot)?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(TryLockError::WouldBlock) => Err(InstallError::Busy {
                root: root.to_path_buf(),
            }),
            Err(TryLockError::Error(error)) => Err(cannot(error)),
        }
    }
}

/// Put `staged` where `target` is, keeping the old folder until the new one is
/// in place so a failure leaves the old plugin as it was.
pub(super) fn swap(
    root: &Path,
    name: &str,
    staged: &Path,
    target: &Path,
) -> Result<(), InstallError> {
    let old = root.join(format!("{ASIDE_PREFIX}{name}-{}", std::process::id()));
    std::fs::rename(target, &old).map_err(|error| InstallError::MoveAside {
        name: name.to_owned(),
        error,
    })?;
    if let Err(error) = std::fs::rename(staged, target) {
        let _ = std::fs::rename(&old, target);
        return Err(InstallError::Swap { error });
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

#[cfg(test)]
mod tests;
