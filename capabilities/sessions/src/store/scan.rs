//! The one look at the store's logs every reader shares: one `read_dir` and
//! the length, modified time and file identity of each `<id>.jsonl`.

use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// What a stat of a log says: enough to tell a log that grew from one that
/// was replaced or cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FileStat {
    pub(super) len: u64,
    /// Modified time, in nanoseconds since the epoch (0 when unreadable).
    pub(super) mtime_ns: i64,
    /// The device and inode (0 where the platform does not say): a log
    /// rewritten by a rename is another file.
    pub(super) dev: u64,
    pub(super) ino: u64,
}

impl FileStat {
    pub(super) fn of(metadata: &Metadata) -> Self {
        let mtime_ns = metadata
            .modified()
            .ok()
            .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |since| {
                i64::try_from(since.as_nanos()).unwrap_or(i64::MAX)
            });
        #[cfg(unix)]
        let (dev, ino) = {
            use std::os::unix::fs::MetadataExt;
            (metadata.dev(), metadata.ino())
        };
        #[cfg(not(unix))]
        let (dev, ino) = (0, 0);
        Self {
            len: metadata.len(),
            mtime_ns,
            dev,
            ino,
        }
    }

    /// Whether `other` is the same file (device and inode).
    pub(super) fn same_file(&self, other: &Self) -> bool {
        self.dev == other.dev && self.ino == other.ino
    }
}

/// One log in the store.
#[derive(Debug, Clone)]
pub(super) struct LogFile {
    /// The id it is stored under: its name without `.jsonl`.
    pub(super) id: String,
    pub(super) path: PathBuf,
    pub(super) stat: FileStat,
}

/// The stat of the log at `path` when it is a plain file (never a link,
/// which no reader follows); `None` when there is none.
pub(super) fn stat_log(path: &Path) -> Option<FileStat> {
    let metadata = std::fs::symlink_metadata(path).ok()?;
    metadata.is_file().then(|| FileStat::of(&metadata))
}

/// Every log in `dir`: each plain file named `<id>.jsonl`, links and
/// directories left out. A directory that cannot be read is the error.
pub(super) fn scan_logs(dir: &Path) -> std::io::Result<Vec<LogFile>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|name| name.strip_suffix(".jsonl")) else {
            continue;
        };
        if id.is_empty() {
            continue;
        }
        // The entry's own metadata: a link is not followed.
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        out.push(LogFile {
            id: id.to_string(),
            path: entry.path(),
            stat: FileStat::of(&metadata),
        });
    }
    Ok(out)
}
