//! The programs lulu keeps running out of a folder, so that what deletes the
//! folder can stop them first: Windows deletes neither a running program's
//! file nor the folder a program runs in.

use std::path::Path;
use std::sync::{Arc, Mutex, Weak};

use session_state::RecoverPoisonedLock as _;

/// What keeps programs running and can stop those of one folder.
pub trait FolderPrograms: Send + Sync {
    /// Stop the programs that run from `folder`, and return once they have
    /// ended. The caller may be inside an async runtime.
    fn stop_in(&self, folder: &Path);
}

/// Every holder of this process that is still there. A process's programs are
/// its own, whichever session started them.
static HOLDERS: Mutex<Vec<Weak<dyn FolderPrograms>>> = Mutex::new(Vec::new());

/// Have [`stop_programs_in`] ask `holder`, for as long as it lives.
pub fn register_folder_programs(holder: Weak<dyn FolderPrograms>) {
    let mut holders = HOLDERS.lock().recover_poisoned();
    holders.retain(|held| held.strong_count() > 0);
    holders.push(holder);
}

/// Stop every program a registered holder runs from `folder`.
pub fn stop_programs_in(folder: &Path) {
    // The lock is let go first: a stop waits on processes.
    let holders: Vec<Arc<dyn FolderPrograms>> = HOLDERS
        .lock()
        .recover_poisoned()
        .iter()
        .filter_map(Weak::upgrade)
        .collect();
    for holder in holders {
        holder.stop_in(folder);
    }
}
