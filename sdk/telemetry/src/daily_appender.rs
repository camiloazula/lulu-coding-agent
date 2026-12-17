//! The daily log files: each day's file opened owner-only, and the files
//! older than the retention window pruned.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

/// File-name prefix of the daily log files: `lulu.log.YYYY-MM-DD`.
pub(crate) const LOG_FILE_PREFIX: &str = "lulu.log";

/// File-name prefix of the daily raw model stream captures
/// (`logger.capture_raw_streams`): `lulu.raw.YYYY-MM-DD`.
pub(crate) const RAW_STREAM_FILE_PREFIX: &str = "lulu.raw";

/// Every daily file the retention prune manages.
const DAILY_FILE_PREFIXES: &[&str] = &[LOG_FILE_PREFIX, RAW_STREAM_FILE_PREFIX];

/// Daily-rolling log writer whose files are owner-private.
///
/// `tracing_appender::rolling::daily` opens each day's file with the umask
/// default (`0644`), which left prompts, tool arguments and tool output in the
/// JSON log readable by every local account. This keeps the same
/// `lulu.log.YYYY-MM-DD` naming (UTC day, like the upstream appender) but
/// opens every file through [`secure_storage::open_private_append`], so the
/// `0600` mode is applied at creation rather than fixed up afterwards. Runs
/// on the `non_blocking` worker thread, so the per-write day check is off the
/// hot path.
///
/// Files older than the retention window (`logger.retention_days`, read live
/// from `retention` so `/logger` changes apply without a restart) are deleted
/// when the appender is created and at every day rollover.
pub(crate) struct PrivateDailyAppender {
    dir: PathBuf,
    day: String,
    file: Option<std::fs::File>,
    retention: Arc<AtomicU32>,
}

impl PrivateDailyAppender {
    pub(crate) fn new(dir: PathBuf, retention: Arc<AtomicU32>) -> Self {
        prune_old_logs(
            &dir,
            chrono::Utc::now().date_naive(),
            retention.load(Ordering::Relaxed),
        );
        Self {
            dir,
            day: String::new(),
            file: None,
            retention,
        }
    }

    pub(crate) fn current_day() -> String {
        chrono::Utc::now().format("%Y-%m-%d").to_string()
    }

    /// The open handle for today's file, rolling over when the UTC day has
    /// changed. A failed open leaves no handle, so the next write retries
    /// instead of wedging on a stale one.
    fn current_file(&mut self) -> std::io::Result<&mut std::fs::File> {
        let day = Self::current_day();
        let file = match self.file.take() {
            Some(file) if self.day == day => file,
            _ => {
                // A new day (not the first open, which `new` already pruned
                // for): the oldest file has aged out of the window.
                if !self.day.is_empty() && self.day != day {
                    prune_old_logs(
                        &self.dir,
                        chrono::Utc::now().date_naive(),
                        self.retention.load(Ordering::Relaxed),
                    );
                }
                let path = self.dir.join(format!("{LOG_FILE_PREFIX}.{day}"));
                let file = secure_storage::open_private_append(&path)?;
                self.day = day;
                file
            }
        };
        Ok(self.file.insert(file))
    }
}

/// Delete the daily log files in `dir` dated more than `retention_days`
/// before `today`; `0` keeps everything. Only regular files named
/// `lulu.log.YYYY-MM-DD` or `lulu.raw.YYYY-MM-DD` are touched: symlinks, directories, and any other
/// name are left alone. Best-effort: a file that cannot be removed is
/// skipped.
pub(crate) fn prune_old_logs(dir: &Path, today: chrono::NaiveDate, retention_days: u32) {
    if retention_days == 0 {
        return;
    }
    let Some(cutoff) = today.checked_sub_days(chrono::Days::new(u64::from(retention_days))) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        // `DirEntry::file_type` does not follow symlinks.
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let name = entry.file_name();
        let Some(date) = name
            .to_str()
            .and_then(|name| {
                DAILY_FILE_PREFIXES
                    .iter()
                    .find_map(|prefix| name.strip_prefix(prefix))
            })
            .and_then(|rest| rest.strip_prefix('.'))
            .filter(|date| date.len() == "YYYY-MM-DD".len())
            .and_then(|date| chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok())
        else {
            continue;
        };
        if date < cutoff {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

impl std::io::Write for PrivateDailyAppender {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.current_file()?.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self.file.as_mut() {
            Some(file) => file.flush(),
            None => Ok(()),
        }
    }
}
