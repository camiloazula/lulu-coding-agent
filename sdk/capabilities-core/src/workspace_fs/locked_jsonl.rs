use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::{open_nofollow, reject_symlink, set_nofollow, set_private_mode};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Tunable retention and locking policy for one locked JSONL file.
#[derive(Debug, Clone, Copy)]
pub struct LockedJsonlOptions {
    pub lock_file_name: &'static str,
    pub max_bytes: u64,
    pub tail_read_bytes: u64,
    pub keep_lines: usize,
    pub lock_timeout: Duration,
    pub retry_interval: Duration,
}

/// Outcome of a best-effort locked JSONL append.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockedJsonlOutcome {
    Appended,
    LockTimeout,
}

/// Journal and manifest files hold tool arguments and results, so every path
/// that can create one (here, the prune staging file, and `open_nofollow`
/// with `create`) makes it owner-private.
fn open_append_nofollow(path: &Path) -> std::io::Result<std::fs::File> {
    reject_symlink(path, "jsonl")?;
    let mut options = std::fs::OpenOptions::new();
    options.create(true).read(true).append(true);
    set_nofollow(&mut options);
    set_private_mode(&mut options);
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "jsonl target is not a regular file",
        ));
    }
    Ok(file)
}

fn unique_tmp_path(final_path: &Path) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let extension = final_path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("jsonl");
    final_path.with_extension(format!("{extension}.{pid}-{nanos}-{seq}.tmp"))
}

fn try_lock_exclusive_bounded(
    lock: &std::fs::File,
    timeout: Duration,
    retry_interval: Duration,
) -> std::io::Result<bool> {
    let started = Instant::now();
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(true),
            Err(std::fs::TryLockError::WouldBlock) => {
                if started.elapsed() >= timeout {
                    return Ok(false);
                }
                std::thread::sleep(retry_interval);
            }
            Err(std::fs::TryLockError::Error(error)) => return Err(error),
        }
    }
}

fn retained_jsonl_tail(
    file: &mut std::fs::File,
    tail_read_bytes: u64,
    keep_lines: usize,
) -> std::io::Result<String> {
    use std::io::{Read as _, Seek as _};

    let len = file.metadata()?.len();
    let start = len.saturating_sub(tail_read_bytes);
    file.seek(std::io::SeekFrom::Start(start))?;
    let mut tail = Vec::new();
    file.take(tail_read_bytes).read_to_end(&mut tail)?;
    if start > 0 {
        match tail.iter().position(|byte| *byte == b'\n') {
            Some(end) => {
                tail.drain(..=end);
            }
            None => tail.clear(),
        }
    }
    let contents = String::from_utf8_lossy(&tail);
    let lines: Vec<&str> = contents.lines().collect();
    let keep = lines.len().saturating_sub(keep_lines);
    let mut kept = lines[keep..].join("\n");
    if !kept.is_empty() {
        kept.push('\n');
    }
    Ok(kept)
}

fn prune_jsonl_by_rename(path: &Path, options: &LockedJsonlOptions) -> std::io::Result<()> {
    use std::io::Write as _;

    let mut source = open_nofollow(path, true, false, false, false)?;
    let kept = retained_jsonl_tail(&mut source, options.tail_read_bytes, options.keep_lines)?;
    drop(source);

    let tmp = unique_tmp_path(path);
    let mut tmp_options = std::fs::OpenOptions::new();
    tmp_options.create_new(true).write(true);
    set_nofollow(&mut tmp_options);
    set_private_mode(&mut tmp_options);
    let mut staged = tmp_options.open(&tmp)?;
    staged.write_all(kept.as_bytes())?;
    staged.sync_all()?;
    drop(staged);

    if let Err(error) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    Ok(())
}

/// Append one JSONL record while holding a sidecar lock. If the file needs
/// pruning, the retained tail is staged into a unique temp file, fsynced, and
/// atomically renamed over the target while the lock is still held.
pub fn append_jsonl_locked(
    path: &Path,
    line: &str,
    options: &LockedJsonlOptions,
) -> std::io::Result<LockedJsonlOutcome> {
    use std::io::Write as _;

    let lock_path = path.with_file_name(options.lock_file_name);
    reject_symlink(&lock_path, "jsonl-lock")?;
    let lock = open_nofollow(&lock_path, true, true, true, false)?;
    if !try_lock_exclusive_bounded(&lock, options.lock_timeout, options.retry_interval)? {
        return Ok(LockedJsonlOutcome::LockTimeout);
    }

    let current = open_nofollow(path, true, true, true, false)?;
    let should_prune = current.metadata()?.len() > options.max_bytes;
    drop(current);
    if should_prune {
        prune_jsonl_by_rename(path, options)?;
    }

    let mut file = open_append_nofollow(path)?;
    file.write_all(line.trim_end_matches('\n').as_bytes())?;
    file.write_all(b"\n")?;
    // No per-append fsync: journal/manifest appends are best-effort indexes.
    // The accepted crash-loss window is the newest line; prune rewrites fsync
    // their staged replacement before the atomic rename.
    file.flush()?;
    Ok(LockedJsonlOutcome::Appended)
}
