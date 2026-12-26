//! The folders an install works in: the staging folders, the lock that keeps
//! two installs into one plugin root apart, and the swap of a plugin for its
//! new folder.
//!
//! An install fetches and unpacks in a staging folder of lulu's home, never in
//! a plugin root: a project's root is in the user's repository, and a clone's
//! configuration holds the address it came from. A staging folder is locked
//! while its install lives, so one that nothing holds was abandoned and is
//! swept by the next install. The landing folder, which an install makes in a
//! plugin root for the moment the plugin takes to move into place, stands
//! unlocked on a file system without locks.

use std::collections::BTreeMap;
use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use super::InstallError;
use crate::record_file;
use crate::source;

/// What a staging folder's name starts with.
const STAGING_PREFIX: &str = ".install-";
/// The file in a staging folder its install holds locked.
const HELD: &str = ".lock";
/// What the folder of a plugin being replaced is renamed to starts with. It is
/// the only copy of the plugin until the new one is in place.
const ASIDE_PREFIX: &str = ".old-";
/// What a replaced folder is renamed to once the new one is in place, to be
/// deleted: it is never put back.
const SPENT_PREFIX: &str = ".gone-";

/// How old a staging folder is swept at when its lock can neither be taken
/// nor be said to be held.
const UNTOLD_AGE: Duration = Duration::from_hours(24);
/// How long an [`InstallLock`] that another holds is waited for before it is
/// tried again.
const LOCK_RETRY: Duration = Duration::from_millis(50);

/// Tells two folders one process names apart.
static NAMED: AtomicU64 = AtomicU64::new(0);

/// Where the staging folders of the installs are, beside the install records.
pub(super) fn stages_dir(installs_root: &Path) -> PathBuf {
    installs_root.join("staging")
}

/// What ends the name of a folder made here: no other process or call gives it,
/// and a later one begins with a later second.
fn unique() -> String {
    let seconds = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let at = NAMED.fetch_add(1, Ordering::Relaxed);
    format!("{seconds}-{}-{at}", std::process::id())
}

/// The lock file at `path`, made private when it is missing. A link left there
/// would have lulu make a file wherever it points.
fn open_lock(path: &Path) -> io::Result<File> {
    if std::fs::symlink_metadata(path).is_ok_and(|metadata| !metadata.is_file()) {
        return Err(io::Error::other("it is not a file"));
    }
    secure_storage::open_private_lock(path)
}

/// The lock file in `locks` that guards `folder` for one `purpose`, named by
/// the folder, so that two spellings of one folder take one lock. It is never
/// removed, only unlocked, and it is kept out of the folder.
fn lock_path(locks: &Path, folder: &Path, purpose: &str) -> PathBuf {
    let folder = dunce::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    locks.join(record_file::hashed_name(
        folder.as_os_str().as_encoded_bytes(),
        purpose,
    ))
}

/// Held while staging folders in `parent` are made or swept, so that none is
/// swept between being made and being locked.
fn gate(locks: &Path, parent: &Path) -> io::Result<File> {
    secure_storage::ensure_private_dir(locks)?;
    let file = open_lock(&lock_path(locks, parent, "stages"))?;
    file.lock()?;
    Ok(file)
}

/// A folder only its owner reads, on Unix.
fn create_private_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        std::fs::DirBuilder::new().mode(0o700).create(dir)
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir(dir)
    }
}

/// A folder an install works in, locked while this lives and removed when it
/// is dropped.
#[derive(Debug)]
pub(super) struct Staging {
    pub(super) dir: PathBuf,
    held: Option<File>,
}

impl Staging {
    /// A fresh private staging folder in `parent`, which exists, after the
    /// abandoned ones there are swept. `locks` is where lulu keeps its locks.
    pub(super) fn new(parent: &Path, locks: &Path) -> Result<Self, InstallError> {
        Self::held_by(parent, locks, File::lock)
    }

    /// [`Self::new`] for the folder of a plugin root a plugin lands in, which
    /// lives only while it moves. A project's file system need not have
    /// locks: the folder then stands unlocked, and one whose lock cannot be
    /// tried is swept only when it is old.
    pub(super) fn landing(root: &Path, locks: &Path) -> Result<Self, InstallError> {
        Self::landing_with(root, locks, File::lock)
    }

    fn landing_with(
        root: &Path,
        locks: &Path,
        lock: impl FnOnce(&File) -> io::Result<()>,
    ) -> Result<Self, InstallError> {
        Self::held_by(root, locks, |file| {
            if let Err(error) = lock(file) {
                tracing::debug!(root = %root.display(), %error, "a landing folder is not locked");
            }
            Ok(())
        })
    }

    fn held_by(
        parent: &Path,
        locks: &Path,
        lock: impl FnOnce(&File) -> io::Result<()>,
    ) -> Result<Self, InstallError> {
        let cannot = |error| InstallError::Staging {
            root: parent.to_path_buf(),
            error,
        };
        let _gate = gate(locks, parent).map_err(cannot)?;
        sweep_stages(parent);
        let dir = parent.join(format!("{STAGING_PREFIX}{}", unique()));
        create_private_dir(&dir).map_err(cannot)?;
        let mut staging = Self { dir, held: None };
        let file = open_lock(&staging.dir.join(HELD)).map_err(cannot)?;
        lock(&file).map_err(cannot)?;
        staging.held = Some(file);
        Ok(staging)
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        // Windows removes no folder while a file in it is locked.
        if let Some(held) = self.held.take() {
            let _ = held.unlock();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The names of the folders in `parent` that start with `prefix`. A link is no
/// folder, so nothing is deleted through one.
fn folders(parent: &Path, prefix: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(parent) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(prefix))
        .collect()
}

/// Remove the staging folders in `parent` that no install holds. Called under
/// [`gate`].
fn sweep_stages(parent: &Path) {
    sweep_stages_with(parent, File::try_lock);
}

fn sweep_stages_with(parent: &Path, try_lock: impl Fn(&File) -> Result<(), TryLockError>) {
    for name in folders(parent, STAGING_PREFIX) {
        let dir = parent.join(name);
        if abandoned(&dir, &try_lock) {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

/// Whether no install holds the staging folder `dir`: it has no lock file, or
/// its lock is taken here. When the lock can neither be taken nor be said to
/// be held, only an old folder is called abandoned.
fn abandoned(dir: &Path, try_lock: impl Fn(&File) -> Result<(), TryLockError>) -> bool {
    let held = dir.join(HELD);
    let taken = match std::fs::symlink_metadata(&held) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return true,
        // No install makes its lock anything but a file.
        Ok(metadata) if !metadata.is_file() => return true,
        Err(error) => Err(TryLockError::Error(error)),
        // Opened for writing too: NFS locks no file that is only read.
        Ok(_) => File::options()
            .read(true)
            .write(true)
            .open(&held)
            .map_err(TryLockError::Error)
            .and_then(|file| {
                try_lock(&file)?;
                let _ = file.unlock();
                Ok(())
            }),
    };
    match taken {
        Ok(()) => true,
        Err(TryLockError::WouldBlock) => false,
        Err(TryLockError::Error(_)) => std::fs::symlink_metadata(dir)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|changed| changed.elapsed().ok())
            .is_some_and(|age| age > UNTOLD_AGE),
    }
}

/// Before an install into `root`: sweep what abandoned installs left there,
/// and [`settle`] the swaps that did not end. Returns the plugins put back.
pub(super) fn tidy(root: &Path, locks: &Path) -> Vec<String> {
    if let Ok(_gate) = gate(locks, root) {
        sweep_stages(root);
    }
    settle(root, locks)
}

/// Finish or undo the swaps that did not end in `root`, unless an install
/// runs there, and return the plugins put back. The root's lock is taken only
/// when there is something to do: an install that waits for it is not kept
/// waiting by one that only looks.
pub(super) fn settle(root: &Path, locks: &Path) -> Vec<String> {
    if folders(root, ASIDE_PREFIX).is_empty() && folders(root, SPENT_PREFIX).is_empty() {
        return Vec::new();
    }
    match InstallLock::take(locks, root) {
        Ok(_lock) => settle_swaps(root),
        Err(_) => Vec::new(),
    }
}

/// The plugin a folder moved aside is the old copy of: `.old-<name>_<unique>`,
/// or `.old-<name>-<pid>` of an earlier lulu. No plugin name holds a `_`.
fn aside_of(folder: &str) -> Option<&str> {
    let rest = folder.strip_prefix(ASIDE_PREFIX)?;
    rest.split_once('_')
        .or_else(|| rest.rsplit_once('-'))
        .map(|(plugin, _)| plugin)
}

/// What the swaps that did not end left in `root`: a plugin with nothing in
/// its place gets its latest old folder back, and every other old folder is
/// removed. Returns the plugins put back. Called while the root's
/// [`InstallLock`] is held, so no swap runs.
pub(super) fn settle_swaps(root: &Path) -> Vec<String> {
    let mut put_back = Vec::new();
    let mut asides: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for folder in folders(root, ASIDE_PREFIX) {
        if let Some(plugin) = aside_of(&folder) {
            asides.entry(plugin.to_owned()).or_default().push(folder);
        }
    }
    for (plugin, mut folders) in asides {
        let target = root.join(&plugin);
        let missing = std::fs::symlink_metadata(&target)
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound);
        if missing {
            // The names of one plugin differ in the second they begin with.
            folders.sort();
            let Some(latest) = folders.pop() else {
                continue;
            };
            if let Err(error) = std::fs::rename(root.join(&latest), &target) {
                tracing::warn!(plugin, %error, "could not put a plugin back in its place");
                continue;
            }
            put_back.push(plugin);
        }
        for folder in folders {
            let _ = std::fs::remove_dir_all(root.join(folder));
        }
    }
    for folder in folders(root, SPENT_PREFIX) {
        let _ = std::fs::remove_dir_all(root.join(folder));
    }
    put_back
}

/// Remove every old folder of `plugin` in `root`, before the plugin itself is
/// removed: none may put it back.
///
/// # Errors
///
/// There is such a folder and an install runs there.
pub(crate) fn forget_swaps(root: &Path, locks: &Path, plugin: &str) -> Result<(), InstallError> {
    let mut old = folders(root, ASIDE_PREFIX);
    old.retain(|folder| aside_of(folder) == Some(plugin));
    if old.is_empty() {
        return Ok(());
    }
    let _lock = InstallLock::take(locks, root)?;
    for folder in old {
        let _ = std::fs::remove_dir_all(root.join(folder));
    }
    Ok(())
}

/// The one install that may change a plugin root, while this is held.
#[derive(Debug)]
pub(super) struct InstallLock {
    file: File,
}

impl Drop for InstallLock {
    fn drop(&mut self) {
        // Closing is not enough: a program another thread is starting holds
        // the file, and so the lock, until it runs.
        let _ = self.file.unlock();
    }
}

impl InstallLock {
    /// [`Self::take`], tried again for as long as `wait` while another holds
    /// the lock, without blocking the async thread.
    pub(super) async fn take_within(
        locks: &Path,
        root: &Path,
        wait: Duration,
    ) -> Result<Self, InstallError> {
        let deadline = Instant::now() + wait;
        loop {
            match Self::take(locks, root) {
                Err(InstallError::Busy { .. }) if Instant::now() < deadline => {
                    tokio::time::sleep(LOCK_RETRY).await;
                }
                taken => return taken,
            }
        }
    }

    /// Take the lock of `root`, kept in `locks`, without waiting.
    pub(super) fn take(locks: &Path, root: &Path) -> Result<Self, InstallError> {
        let path = lock_path(locks, root, "lock");
        let cannot = |error| InstallError::Lock {
            path: path.clone(),
            error,
        };
        secure_storage::ensure_private_dir(locks).map_err(cannot)?;
        let file = open_lock(&path).map_err(cannot)?;
        match file.try_lock() {
            Ok(()) => Ok(Self { file }),
            Err(TryLockError::WouldBlock) => Err(InstallError::Busy {
                root: root.to_path_buf(),
            }),
            Err(TryLockError::Error(error)) => Err(cannot(error)),
        }
    }
}

/// Move the folder `from` to `to`: renamed, or copied when the two are on
/// different file systems. What is renamed into a plugin's place must be on
/// the root's own.
pub(super) fn carry(from: &Path, to: &Path) -> Result<(), InstallError> {
    carry_with(from, to, |from, to| std::fs::rename(from, to))
}

fn carry_with(
    from: &Path,
    to: &Path,
    rename: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<(), InstallError> {
    match rename(from, to) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
            Ok(source::copy_tree(from, to)?)
        }
        Err(error) => Err(InstallError::Place { error }),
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
    // Windows renames no folder a program runs in: the plugin's servers and
    // hooks end first, as before a removal.
    if cfg!(windows) {
        capabilities_core::stop_programs_in(target);
    }
    // A name of its own: an old folder left half deleted is in no one's way.
    let unique = unique();
    let old = root.join(format!("{ASIDE_PREFIX}{name}_{unique}"));
    std::fs::rename(target, &old).map_err(|error| InstallError::MoveAside {
        name: name.to_owned(),
        error,
    })?;
    if let Err(error) = std::fs::rename(staged, target) {
        let _ = std::fs::rename(&old, target);
        return Err(InstallError::Swap { error });
    }
    let spent = root.join(format!("{SPENT_PREFIX}{name}_{unique}"));
    let doomed = match std::fs::rename(&old, &spent) {
        Ok(()) => spent,
        Err(_) => old,
    };
    let _ = std::fs::remove_dir_all(doomed);
    Ok(())
}

#[cfg(test)]
mod tests;
