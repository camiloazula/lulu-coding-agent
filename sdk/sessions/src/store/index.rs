//! The store's index, `index.sqlite` beside the logs
//! (`docs/design/sessions.md`, "The index"): what a session list says about
//! each log, kept so that listing, the pinned list, a session's meta and the
//! prune need not replay every log. It is never the truth: the logs are, and
//! every row can be rebuilt from its log.
//!
//! Before it answers, the index is brought up to the logs: one `read_dir`
//! and a stat of each log, compared with the rows. A log the same as its row
//! is skipped, unless it was modified too close to when its row was written
//! to trust; one that grew (or such a fresh one) is read from where its row
//! stopped, once its first 64 bytes and the 64 bytes before that point are
//! still the ones the row saw; any other is replayed whole. Logs are read
//! outside any transaction, and what changed is written in one; a fresh row
//! read again to find nothing new is not written while it would still be too
//! fresh, so lists after a save, once its row is written, write nothing until
//! the window passes, and then once. Whatever goes
//! wrong with the index (it cannot be opened or written, a newer build wrote
//! it, a statement fails) makes that call replay the logs instead: the index
//! only ever warns, and a save never waits on it nor fails because of it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use capabilities_core::RecoverPoisonedLock;
use rusqlite::{Connection, ErrorCode};

use super::scan::{stat_log, FileStat};
use super::summary::Summary;

mod open;
mod schema;
mod sync;

use open::{open, quarantine};
use sync::{summary_at, sync_all, sync_one};

/// The index's file in the store's directory. SQLite keeps `-wal`, `-shm`
/// or `-journal` files beside it; none of them is ever pruned.
pub(super) const INDEX_FILE: &str = "index.sqlite";

/// The name a damaged index is put aside under, before its time.
const CORRUPT_PREFIX: &str = "index.sqlite.corrupt-";

/// How long a write waits for another process's write to the index (a
/// save's note waits for none).
const BUSY: Duration = Duration::from_secs(2);

/// How long an index that could not be opened is left alone before it is
/// tried again.
const BACK_OFF: Duration = Duration::from_secs(60);

/// The most bytes a row keeps of its log's start, and before `indexed_to`.
const FENCE: usize = 64;

/// A file system's modified times may be this coarse: a row written less
/// than this after its log's modified time cannot tell a later change of
/// the same length from none, so the log is read again.
const MTIME_GRAIN_NS: i64 = 2_000_000_000;

/// The columns a summary is read from, in [`summary_at`]'s order.
const SUMMARY_COLUMNS: &str =
    "head_id, has_head, created, cwd, model, saved_at, roles, first_title, given_title, archived, pinned";

/// The index said nothing: the caller replays the logs.
#[derive(Debug)]
pub(super) struct Off;

/// Why the index failed.
#[derive(Debug, thiserror::Error)]
enum Failure {
    #[error("sqlite: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("integrity check: {0}")]
    Damaged(String),
}

impl Failure {
    fn code(&self) -> Option<ErrorCode> {
        match self {
            Self::Sql(error) => error.sqlite_error_code(),
            Self::Io(_) | Self::Damaged(_) => None,
        }
    }

    /// Whether the file is not a sound database: it is put aside and rebuilt.
    fn is_corrupt(&self) -> bool {
        matches!(self, Self::Damaged(_))
            || matches!(
                self.code(),
                Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
            )
    }

    /// Whether the open index's file was moved or removed under it: closed,
    /// and opened again (a new one) at the next use.
    fn has_moved(&self) -> bool {
        matches!(
            self,
            Self::Sql(rusqlite::Error::SqliteFailure(error, _))
                if error.extended_code == rusqlite::ffi::SQLITE_READONLY_DBMOVED
        )
    }

    /// Whether the index can never be written here (a read-only file or
    /// file system, no permission): it stays off for this process.
    fn is_read_only(&self) -> bool {
        match self {
            Self::Io(error) => matches!(
                error.kind(),
                std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem
            ),
            _ => {
                !self.has_moved()
                    && matches!(
                        self.code(),
                        Some(ErrorCode::ReadOnly | ErrorCode::PermissionDenied)
                    )
            }
        }
    }

    /// Whether the index cannot be opened now (a directory in its place, no
    /// file handle left): left alone for [`BACK_OFF`] before it is tried
    /// again.
    fn cannot_open(&self) -> bool {
        matches!(self.code(), Some(ErrorCode::CannotOpen))
    }

    /// Whether another process holds the index's write lock.
    fn is_busy(&self) -> bool {
        matches!(
            self.code(),
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
        )
    }
}

/// The index of one store, shared by its clones; [`Index::off`] has none.
#[derive(Clone, Default)]
pub(super) struct Index {
    shared: Option<Arc<Shared>>,
}

impl std::fmt::Debug for Index {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Index")
            .field("on", &self.shared.is_some())
            .finish()
    }
}

struct Shared {
    dir: PathBuf,
    /// Opened at the first use, and again after a failure.
    state: Mutex<State>,
    /// Whether the last use failed: the first failure warns, the next only
    /// debug, until one succeeds.
    failing: AtomicBool,
    /// How many logs were replayed whole, how many read from where their row
    /// stopped, how many rows committed syncs put or deleted, and how many
    /// times the index was opened.
    full: AtomicUsize,
    tail: AtomicUsize,
    written: AtomicUsize,
    opens: AtomicUsize,
    /// [`MTIME_GRAIN_NS`], or 0 where a test trusts every modified time.
    grain_ns: AtomicI64,
}

enum State {
    /// Not open: the next list, meta or prune opens it.
    Closed,
    /// Open, on the file it was opened on (to put aside only that one).
    Open(Connection, Option<FileStat>),
    /// Off: every call replays the logs, for good (`None`: a newer build's
    /// index, or one that can never be written here) or until the time
    /// given (one that could not be opened).
    Off(Option<Instant>),
}

/// One row: a log's summary, and which bytes of which file it covers.
struct Row {
    summary: Summary,
    stat: FileStat,
    /// When the log was read for this row (just before its stat), in
    /// nanoseconds since the epoch.
    indexed_at_ns: i64,
    indexed_to: u64,
    /// The (at most 64) bytes before `indexed_to`.
    fence: Vec<u8>,
    /// The log's first (at most 64) bytes: its `session` record's id and
    /// time.
    head: Vec<u8>,
}

/// What a sync knows of a row before it reads the log.
#[derive(Clone, Copy)]
struct Known {
    stat: FileStat,
    indexed_at_ns: i64,
}

/// What a sync does with a log's row.
enum Write {
    Put(Box<Row>),
    /// The log was not there: the row goes unless a log is there again.
    Gone,
    /// The log could not be read: the row goes, as a listing leaves it out.
    Drop,
}

/// Whether a use of the index waits for another to finish.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wait {
    /// A list, a meta or the prune: waits for this process's other use, and
    /// up to [`BUSY`] for another process's write.
    Yes,
    /// A save's note: waits for nothing, and leaves the row to the next sync
    /// when the index is busy.
    No,
}

impl Index {
    /// The index of the store at `dir`, opened at its first use.
    pub(super) fn new(dir: &Path) -> Self {
        Self {
            shared: Some(Arc::new(Shared {
                dir: dir.to_path_buf(),
                state: Mutex::new(State::Closed),
                failing: AtomicBool::new(false),
                full: AtomicUsize::new(0),
                tail: AtomicUsize::new(0),
                written: AtomicUsize::new(0),
                opens: AtomicUsize::new(0),
                grain_ns: AtomicI64::new(MTIME_GRAIN_NS),
            })),
        }
    }

    /// No index: every call replays the logs.
    #[cfg(test)]
    pub(super) fn off() -> Self {
        Self { shared: None }
    }

    /// The summaries a list shows, the index brought up to the logs first:
    /// logs with a `session` record, in list order, at most `limit`.
    pub(super) fn list(&self, limit: usize) -> Result<Vec<Summary>, Off> {
        self.with("list", Wait::Yes, |conn, shared| {
            sync_all(conn, shared)?;
            let sql = format!(
                "SELECT {SUMMARY_COLUMNS} FROM sessions WHERE has_head = 1 \
                 ORDER BY saved_ns IS NULL, saved_ns DESC, head_id, id LIMIT ?1"
            );
            let limit = i64::try_from(limit).unwrap_or(i64::MAX);
            let mut statement = conn.prepare(&sql)?;
            let rows = statement
                .query_map([limit], |row| summary_at(row, 0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
    }

    /// The summaries of the pinned sessions, in no order (the caller sorts
    /// them by pin), the index brought up to the logs first.
    pub(super) fn pinned(&self) -> Result<Vec<Summary>, Off> {
        self.with("pinned", Wait::Yes, |conn, shared| {
            sync_all(conn, shared)?;
            let sql = format!(
                "SELECT {SUMMARY_COLUMNS} FROM sessions \
                 WHERE pinned IS NOT NULL AND archived = 0 AND has_head = 1"
            );
            let mut statement = conn.prepare(&sql)?;
            let rows = statement
                .query_map([], |row| summary_at(row, 0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
    }

    /// The summary of the log saved under `id`, that one log brought up to
    /// date first; `None` when there is none, or it cannot be read.
    pub(super) fn summary(&self, id: &str) -> Result<Option<Summary>, Off> {
        self.with("meta", Wait::Yes, |conn, shared| sync_one(conn, shared, id))
    }

    /// Bring the row of the log saved under `id` up to date, after an append
    /// to it, without waiting: when this process's index is in use (a list
    /// rebuilding it) or another process is writing it, the row is left to
    /// the next sync, which finds the log grown. Best-effort.
    pub(super) fn note(&self, id: &str) {
        let _ = self.with("note", Wait::No, |conn, shared| {
            conn.busy_timeout(Duration::ZERO)?;
            let synced = sync_one(conn, shared, id);
            conn.busy_timeout(BUSY)?;
            synced.map(drop)
        });
    }

    /// Drop the row of a session that was deleted. Best-effort.
    pub(super) fn forget(&self, id: &str) {
        let _ = self.with("forget", Wait::Yes, |conn, _| {
            conn.execute("DELETE FROM sessions WHERE id = ?1", [id])?;
            Ok(())
        });
    }

    /// The ids of every log past the newest `keep`, in list order (the
    /// oldest last save last), the index brought up to the logs first.
    pub(super) fn ranked_past(&self, keep: usize) -> Result<Vec<String>, Off> {
        self.with("prune", Wait::Yes, |conn, shared| {
            sync_all(conn, shared)?;
            let keep = i64::try_from(keep).unwrap_or(i64::MAX);
            let mut statement = conn.prepare(
                "SELECT id FROM sessions \
                 ORDER BY saved_ns IS NULL, saved_ns DESC, head_id, id LIMIT -1 OFFSET ?1",
            )?;
            let ids = statement
                .query_map([keep], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?;
            Ok(ids)
        })
    }

    /// How many logs this index replayed whole, and how many it read from
    /// where their row stopped.
    #[cfg(test)]
    pub(super) fn reads(&self) -> (usize, usize) {
        self.shared.as_deref().map_or((0, 0), |shared| {
            (
                shared.full.load(Ordering::Relaxed),
                shared.tail.load(Ordering::Relaxed),
            )
        })
    }

    /// How many times this index was opened.
    #[cfg(test)]
    pub(super) fn opens(&self) -> usize {
        self.shared
            .as_deref()
            .map_or(0, |shared| shared.opens.load(Ordering::Relaxed))
    }

    /// How many rows this index put or deleted, in committed syncs.
    #[cfg(test)]
    pub(super) fn written(&self) -> usize {
        self.shared
            .as_deref()
            .map_or(0, |shared| shared.written.load(Ordering::Relaxed))
    }

    /// Trust every modified time, however close to when its row was
    /// written, so a test can count what is read.
    #[cfg(test)]
    pub(super) fn trust_mtimes(&self) {
        self.set_grain(0);
    }

    /// Take modified times to be `grain_ns` coarse, so a test can end a
    /// row's window without waiting for it.
    #[cfg(test)]
    pub(super) fn set_grain(&self, grain_ns: i64) {
        if let Some(shared) = self.shared.as_deref() {
            shared.grain_ns.store(grain_ns, Ordering::Relaxed);
        }
    }

    /// Hold the index as a long use of it does (a list rebuilding it).
    #[cfg(test)]
    pub(super) fn hold(&self) -> Option<std::sync::MutexGuard<'_, impl Sized>> {
        self.shared
            .as_deref()
            .map(|shared| shared.state.lock().recover_poisoned())
    }

    /// Run `op` on the open index. [`Off`] when there is no index, it is
    /// off, it cannot be opened, or `op` fails; not waiting (a save's note),
    /// also when it is in use or not open (a note never opens it: opening,
    /// checking and preparing it are a list's work). A failure closes it, so
    /// the next use opens it again; a damaged file is put aside first, one
    /// that can never be written here stays off, and one that cannot be
    /// opened is left alone for [`BACK_OFF`].
    fn with<T>(
        &self,
        what: &'static str,
        wait: Wait,
        op: impl FnOnce(&mut Connection, &Shared) -> Result<T, Failure>,
    ) -> Result<T, Off> {
        let shared = self.shared.as_deref().ok_or(Off)?;
        // No store yet: nothing to index, and nothing is made.
        if !shared.dir.is_dir() {
            return Err(Off);
        }
        let mut state = match wait {
            Wait::Yes => shared.state.lock().recover_poisoned(),
            Wait::No => match shared.state.try_lock().recover_poisoned() {
                Some(state) => state,
                None => return Err(Off),
            },
        };
        // An index file moved or removed under the open one: a new one is
        // opened (by a list; a note leaves it).
        if let State::Open(_, Some(file)) = &*state {
            let there = stat_log(&shared.dir.join(INDEX_FILE));
            if !there.is_some_and(|there| there.same_file(file)) {
                *state = State::Closed;
            }
        }
        let due = matches!(*state, State::Off(Some(until)) if Instant::now() >= until);
        if matches!(*state, State::Closed) || due {
            if wait == Wait::No {
                return Err(Off);
            }
            shared.opens.fetch_add(1, Ordering::Relaxed);
            *state = match open(&shared.dir) {
                Ok(Some((conn, file))) => State::Open(conn, file),
                Ok(None) => {
                    tracing::warn!(
                        dir = %shared.dir.display(),
                        "the session index was written by a newer build; listing replays the logs"
                    );
                    State::Off(None)
                }
                Err(failure) => {
                    shared.failed(what, &failure);
                    *state = shared.after_failure(&failure, None, true);
                    return Err(Off);
                }
            };
        }
        let State::Open(conn, file) = &mut *state else {
            return Err(Off);
        };
        let file = *file;
        match op(conn, shared) {
            Ok(out) => {
                shared.failing.store(false, Ordering::Relaxed);
                Ok(out)
            }
            // Not waiting, another process's write is no failure: the next
            // sync reads what this one left.
            Err(failure) if wait == Wait::No && failure.is_busy() => {
                let _ = conn.busy_timeout(BUSY);
                Err(Off)
            }
            Err(failure) => {
                shared.failed(what, &failure);
                *state = shared.after_failure(&failure, file, false);
                Err(Off)
            }
        }
    }
}

impl Shared {
    fn failed(&self, what: &str, failure: &Failure) {
        if self.failing.swap(true, Ordering::Relaxed) {
            tracing::debug!(op = what, error = %failure, "the session index failed again; replaying the logs");
        } else {
            tracing::warn!(op = what, error = %failure, "the session index failed; this call replays the logs");
        }
    }

    /// What the index becomes after `failure` (`opening` it, or using the
    /// one open on `file`): off for good when it can never be written here,
    /// off for [`BACK_OFF`] when it could not be opened, else closed, to be
    /// opened again at the next use (a moved file among them), a damaged
    /// file put aside first.
    fn after_failure(&self, failure: &Failure, file: Option<FileStat>, opening: bool) -> State {
        if failure.is_read_only() {
            tracing::warn!(
                dir = %self.dir.display(),
                error = %failure,
                "the session index cannot be written here; listing replays the logs until lulu starts again"
            );
            return State::Off(None);
        }
        if failure.is_corrupt() {
            if let Err(error) = quarantine(&self.dir, file) {
                tracing::warn!(%error, "could not put the damaged session index aside");
            }
            return State::Closed;
        }
        if failure.has_moved() {
            return State::Closed;
        }
        if opening || failure.cannot_open() {
            return State::Off(Some(Instant::now() + BACK_OFF));
        }
        State::Closed
    }
}

/// Now, in nanoseconds since the epoch.
fn now_ns() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_nanos()).unwrap_or(i64::MAX)
        })
}
