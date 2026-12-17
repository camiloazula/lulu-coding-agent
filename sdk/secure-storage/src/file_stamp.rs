//! One version of a file, as the file system tells it.

use std::path::Path;
use std::time::SystemTime;

/// One version of a file, as far as the file system says: when it was last
/// modified and, on Unix, which inode it is. Every atomic write
/// ([`write_private_atomic`](crate::write_private_atomic)) puts a new inode in
/// place, so two writes in one clock tick still tell apart, which their
/// modification times alone do not.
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
