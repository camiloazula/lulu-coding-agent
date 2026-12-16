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

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use capabilities_core::RecoverPoisonedLock;
use rusqlite::{
    params, Connection, ErrorCode, OpenFlags, OptionalExtension as _, TransactionBehavior,
};

use super::log::Head;
use super::scan::{scan_logs, stat_log, FileStat};
use super::summary::{saved_ns, Roles, Summary};

mod schema;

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
            Wait::No => match shared.state.try_lock() {
                Ok(state) => state,
                Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
                Err(TryLockError::WouldBlock) => return Err(Off),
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

/// The index open, and the file it was opened on.
type Opened = (Connection, Option<FileStat>);

/// Open the index in `dir`; `None` when a newer build wrote it. A file that
/// is not a sound database is put aside and a new one made.
fn open(dir: &Path) -> Result<Option<Opened>, Failure> {
    // SQLite's no-follow refuses a link anywhere in the path (macOS's
    // `/var` is one), so the folder's own links are resolved first and only
    // the index's name is never followed.
    let path = dir.canonicalize()?.join(INDEX_FILE);
    create_private(&path)?;
    // The file checked: only this one is put aside if it is damaged.
    let file = stat_log(&path);
    match connect(&path) {
        Err(failure) if failure.is_corrupt() => {
            tracing::warn!(error = %failure, "the session index is damaged; rebuilding it from the logs");
            quarantine(dir, file)?;
            create_private(&path)?;
            let file = stat_log(&path);
            Ok(connect(&path)?.map(|conn| (conn, file)))
        }
        other => Ok(other?.map(|conn| (conn, file))),
    }
}

fn connect(path: &Path) -> Result<Option<Connection>, Failure> {
    // Never through a link at the path.
    let mut conn =
        Connection::open_with_flags(path, OpenFlags::default() | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
    conn.busy_timeout(BUSY)?;
    let check: String = conn.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if check != "ok" {
        return Err(Failure::Damaged(check));
    }
    // Asked before anything is changed: a newer build's index is left as
    // it is, journal mode included.
    if schema::version(&conn)? > schema::VERSION {
        return Ok(None);
    }
    // WAL lets a list read while another process writes; a file system that
    // cannot hold one (a network home) keeps the rollback journal.
    let mode = conn.query_row("PRAGMA journal_mode = WAL", [], |row| {
        row.get::<_, String>(0)
    });
    if !matches!(&mode, Ok(mode) if mode.eq_ignore_ascii_case("wal")) {
        tracing::debug!(?mode, "the session index keeps the rollback journal");
    }
    conn.execute_batch("PRAGMA synchronous = NORMAL")?;
    match schema::prepare(&mut conn)? {
        schema::Schema::Ready => Ok(Some(conn)),
        schema::Schema::Newer => Ok(None),
    }
}

/// Make the index's file owner-only (`0600`) before SQLite opens it, never
/// through a link: a missing one is made so, and an existing one (and its
/// `-wal`, `-shm` and `-journal`) loses any group or other permission.
/// SQLite gives the files it makes beside it the index's mode.
fn create_private(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(std::io::Error::other(
                "the session index is a link; it is not followed",
            ))
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            match options.open(path) {
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(error) => return Err(error),
    }
    #[cfg(unix)]
    for suffix in ["", "-wal", "-shm", "-journal"] {
        use std::os::unix::fs::PermissionsExt;
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        let file = PathBuf::from(name);
        let Ok(metadata) = std::fs::symlink_metadata(&file) else {
            continue;
        };
        let mode = metadata.permissions().mode() & 0o777;
        if metadata.is_file() && mode & 0o077 != 0 {
            let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode & 0o700));
        }
    }
    Ok(())
}

/// Put a damaged index aside: each of `index.sqlite`, `-wal`, `-shm` and
/// `-journal` renamed to `index.sqlite.corrupt-<time>` (with its suffix), so
/// the next open makes a new one; only while the file at the path is still
/// `damaged`, the one found damaged (another process may have put it aside
/// and made a new one already). Then the older sets go: the one just made
/// and the newest one there are kept.
fn quarantine(dir: &Path, damaged: Option<FileStat>) -> std::io::Result<()> {
    let path = dir.join(INDEX_FILE);
    let still = match (damaged, stat_log(&path)) {
        (Some(damaged), Some(now)) => damaged.same_file(&now),
        // Where the file found damaged is not known, the one there is it.
        (None, Some(_)) => true,
        (_, None) => false,
    };
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%S%.3fZ").to_string();
    if still {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let from = dir.join(format!("{INDEX_FILE}{suffix}"));
            if std::fs::symlink_metadata(&from).is_ok() {
                std::fs::rename(&from, dir.join(format!("{CORRUPT_PREFIX}{stamp}{suffix}")))?;
            }
        }
        tracing::warn!(dir = %dir.display(), "put the damaged session index aside");
    }
    // A set's stamp: its name after the prefix, up to its suffix.
    let stamp_of = |name: &str| -> Option<String> {
        let rest = name.strip_prefix(CORRUPT_PREFIX)?;
        Some(rest.split('-').next().unwrap_or(rest).to_string())
    };
    let names: Vec<String> = std::fs::read_dir(dir)?
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with(CORRUPT_PREFIX))
        .collect();
    let newest = names.iter().filter_map(|name| stamp_of(name)).max();
    for name in &names {
        let set = stamp_of(name);
        if set.as_deref() != Some(stamp.as_str()) && set != newest {
            let _ = std::fs::remove_file(dir.join(name));
        }
    }
    Ok(())
}

/// What to do with a log, from its stat and its row's.
enum Plan {
    /// The same file, length and modified time, and the row written well
    /// after that time: nothing to read.
    Skip,
    /// The same file, longer, or as long while its row was written too soon
    /// after its modified time to trust (a change of the same length may
    /// not show in the stat): read on from the row once its head and fence
    /// hold, and the row written again with a newer read time, unless the
    /// read found nothing new and that time would leave the row as fresh
    /// ([`only_read_again`]); a fence that no longer holds replays it whole.
    Tail,
    /// Another file, a shorter one, one changed without growing since a row
    /// that could be trusted (an append always grows a log, so it was
    /// written over), or none indexed: replay it whole.
    Full,
}

fn plan(now: FileStat, known: Option<Known>, grain_ns: i64) -> Plan {
    let Some(was) = known else {
        return Plan::Full;
    };
    let fresh = was.stat.mtime_ns.saturating_add(grain_ns) > was.indexed_at_ns;
    if was.stat == now && !fresh {
        return Plan::Skip;
    }
    let same = was.stat.same_file(&now);
    if same && (now.len > was.stat.len || (now.len == was.stat.len && fresh)) {
        return Plan::Tail;
    }
    Plan::Full
}

/// Bring every row up to the logs in the store: rows of logs that changed
/// are read again, rows of logs that are gone dropped, logs with no row
/// replayed whole.
fn sync_all(conn: &mut Connection, shared: &Shared) -> Result<(), Failure> {
    let logs = scan_logs(&shared.dir)?;
    let known = known_rows(conn)?;
    let grain = shared.grain_ns.load(Ordering::Relaxed);
    let mut writes = Vec::new();
    for log in &logs {
        let was = match plan(log.stat, known.get(&log.id).copied(), grain) {
            Plan::Skip => continue,
            Plan::Tail => load_row(conn, &log.id)?,
            Plan::Full => None,
        };
        let read = read_log(shared, &log.id, &log.path, was.as_ref());
        if !only_read_again(was.as_ref(), &read, grain) {
            writes.push((log.id.clone(), read));
        }
    }
    let present: HashSet<&str> = logs.iter().map(|log| log.id.as_str()).collect();
    for id in known.keys() {
        if !present.contains(id.as_str()) {
            writes.push((id.clone(), Write::Gone));
        }
    }
    write(conn, shared, writes)
}

/// Bring the row of the log saved under `id` up to date, and return its
/// summary.
fn sync_one(conn: &mut Connection, shared: &Shared, id: &str) -> Result<Option<Summary>, Failure> {
    let path = log_path(&shared.dir, id);
    let row = load_row(conn, id)?;
    let Some(stat) = stat_log(&path) else {
        if row.is_some() {
            write(conn, shared, vec![(id.to_string(), Write::Gone)])?;
        }
        return Ok(None);
    };
    let known = row.as_ref().map(|row| Known {
        stat: row.stat,
        indexed_at_ns: row.indexed_at_ns,
    });
    let grain = shared.grain_ns.load(Ordering::Relaxed);
    let was = match plan(stat, known, grain) {
        Plan::Skip => return Ok(row.map(|row| row.summary)),
        Plan::Tail => row,
        Plan::Full => None,
    };
    let read = read_log(shared, id, &path, was.as_ref());
    let summary = match &read {
        Write::Put(row) => Some(row.summary.clone()),
        Write::Gone | Write::Drop => None,
    };
    if !only_read_again(was.as_ref(), &read, grain) {
        write(conn, shared, vec![(id.to_string(), read)])?;
    }
    Ok(summary)
}

/// Whether `read`, a log read on from its row `was`, says nothing the row
/// does not (the whole row the same but its read time) while its read time
/// still falls within `grain_ns` of the log's modified time. Such a row is
/// not written: writing it would only move its read time and leave it as
/// fresh, so every sync would write it again until the window passed. Left
/// as it is, the next sync reads the log's tail again (often nothing), and
/// the first to read it past the window writes it once, after which it is
/// skipped.
fn only_read_again(was: Option<&Row>, read: &Write, grain_ns: i64) -> bool {
    let (Some(was), Write::Put(now)) = (was, read) else {
        return false;
    };
    // Every field named, so a new one cannot be left out of the comparison.
    let Row {
        summary,
        stat,
        indexed_at_ns,
        indexed_to,
        fence,
        head,
    } = now.as_ref();
    stat.mtime_ns.saturating_add(grain_ns) > *indexed_at_ns
        && *summary == was.summary
        && *stat == was.stat
        && *indexed_to == was.indexed_to
        && *fence == was.fence
        && *head == was.head
}

fn log_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.jsonl"))
}

/// Read the log at `path` into a row: on from `resumed` when it is a row of
/// this same file, the file no shorter, its first bytes still the row's head
/// and the bytes before its `indexed_to` still its fence; else whole. Only
/// whole lines are folded (and a last line with no newline when it reads
/// whole), so a line still being written is read once it is complete.
fn read_log(shared: &Shared, id: &str, path: &Path, resumed: Option<&Row>) -> Write {
    match try_read_log(shared, id, path, resumed) {
        Ok(Some(row)) => Write::Put(Box::new(row)),
        Ok(None) => Write::Gone,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Write::Gone,
        Err(error) => {
            tracing::debug!(session.id = %id, %error, "a session log could not be read for the index");
            Write::Drop
        }
    }
}

fn try_read_log(
    shared: &Shared,
    id: &str,
    path: &Path,
    resumed: Option<&Row>,
) -> std::io::Result<Option<Row>> {
    // Never through a link, as every reader of a log.
    if stat_log(path).is_none() {
        return Ok(None);
    }
    let mut file = File::open(path)?;
    // Taken before the stat: a change after it may be missed by the stat,
    // and a modified time this close says so ([`plan`]).
    let indexed_at_ns = now_ns();
    let stat = FileStat::of(&file.metadata()?);
    let head = read_range(&mut file, 0, (FENCE as u64).min(stat.len))?;
    let mut tail = None;
    if let Some(row) = resumed {
        if row.stat.same_file(&stat)
            && stat.len >= row.stat.len
            && row.indexed_to <= stat.len
            && row.fence.len() as u64 <= row.indexed_to
            && head.starts_with(&row.head)
        {
            let fence_at = row.indexed_to - row.fence.len() as u64;
            let bytes = read_range(&mut file, fence_at, stat.len)?;
            let kept = row.fence.len();
            if bytes.len() >= kept && bytes[..kept] == row.fence[..] {
                tail = Some((row.summary.clone(), fence_at, bytes, kept));
            }
        }
    }
    let (mut summary, base, bytes, skip) = if let Some(tail) = tail {
        shared.tail.fetch_add(1, Ordering::Relaxed);
        tail
    } else {
        shared.full.fetch_add(1, Ordering::Relaxed);
        let bytes = read_range(&mut file, 0, stat.len)?;
        (Summary::default(), 0, bytes, 0)
    };
    let end = skip + consume(&mut summary, id, &bytes[skip..]);
    Ok(Some(Row {
        summary,
        stat,
        indexed_at_ns,
        indexed_to: base + end as u64,
        fence: bytes[end.saturating_sub(FENCE)..end].to_vec(),
        head,
    }))
}

/// The bytes of `file` from `from` to `to` (fewer when it is shorter now).
fn read_range(file: &mut File, from: u64, to: u64) -> std::io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::with_capacity(usize::try_from(to.saturating_sub(from)).unwrap_or(0));
    file.take(to.saturating_sub(from)).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Fold the lines of `bytes` into `summary`, and say how many bytes were
/// folded: every line a newline ends, and a last one without when it reads
/// as a whole record.
fn consume(summary: &mut Summary, session: &str, bytes: &[u8]) -> usize {
    let mut consumed = 0;
    for piece in bytes.split_inclusive(|byte| *byte == b'\n') {
        if let Some(line) = piece.strip_suffix(b"\n") {
            summary.feed(session, &String::from_utf8_lossy(line));
        } else if !summary.feed_whole(session, &String::from_utf8_lossy(piece)) {
            break;
        }
        consumed += piece.len();
    }
    consumed
}

/// Apply a sync's writes in one transaction; with none (every log skipped
/// or only read again), no transaction is begun.
fn write(
    conn: &mut Connection,
    shared: &Shared,
    writes: Vec<(String, Write)>,
) -> Result<(), Failure> {
    if writes.is_empty() {
        return Ok(());
    }
    let dir = shared.dir.as_path();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Rows put or deleted, counted once they are committed.
    let mut changed = 0;
    {
        let mut put = tx.prepare(
            "INSERT OR REPLACE INTO sessions (
                id, head_id, has_head, created, cwd, model, saved_at, saved_ns, roles,
                first_title, given_title, archived, pinned,
                log_len, log_mtime_ns, log_dev, log_ino, indexed_at_ns, indexed_to, fence, head
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)",
        )?;
        let mut drop = tx.prepare("DELETE FROM sessions WHERE id = ?1")?;
        for (id, write) in &writes {
            match write {
                Write::Put(row) => {
                    let summary = &row.summary;
                    let head = summary.head.as_ref();
                    changed += put.execute(params![
                        id,
                        head.map_or("", |head| head.id.as_str()),
                        head.is_some(),
                        head.map_or("", |head| head.at.as_str()),
                        summary.cwd,
                        summary.model,
                        summary.saved_at,
                        saved_ns(summary.saved_at.as_deref()),
                        summary.messages.roles,
                        summary.messages.first_title,
                        summary.title,
                        summary.archived,
                        summary.pinned.map(|pinned| pinned as i64),
                        row.stat.len as i64,
                        row.stat.mtime_ns,
                        row.stat.dev as i64,
                        row.stat.ino as i64,
                        row.indexed_at_ns,
                        row.indexed_to as i64,
                        row.fence,
                        row.head,
                    ])?;
                }
                Write::Gone if stat_log(&log_path(dir, id)).is_some() => {}
                Write::Gone | Write::Drop => {
                    changed += drop.execute([id])?;
                }
            }
        }
    }
    tx.commit()?;
    shared.written.fetch_add(changed, Ordering::Relaxed);
    Ok(())
}

/// What a sync needs of every row before reading any log, by id.
fn known_rows(conn: &Connection) -> rusqlite::Result<HashMap<String, Known>> {
    let mut statement = conn.prepare(
        "SELECT id, log_len, log_mtime_ns, log_dev, log_ino, indexed_at_ns FROM sessions",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                Known {
                    stat: stat_at(row, 1)?,
                    indexed_at_ns: row.get(5)?,
                },
            ))
        })?
        .collect::<rusqlite::Result<HashMap<_, _>>>()?;
    Ok(rows)
}

/// The whole row of `id`, when there is one.
fn load_row(conn: &Connection, id: &str) -> rusqlite::Result<Option<Row>> {
    let sql = format!(
        "SELECT {SUMMARY_COLUMNS}, log_len, log_mtime_ns, log_dev, log_ino, \
         indexed_at_ns, indexed_to, fence, head FROM sessions WHERE id = ?1"
    );
    conn.query_row(&sql, [id], |row| {
        Ok(Row {
            summary: summary_at(row, 0)?,
            stat: stat_at(row, 11)?,
            indexed_at_ns: row.get(15)?,
            indexed_to: row.get::<_, i64>(16)? as u64,
            fence: row.get(17)?,
            head: row.get(18)?,
        })
    })
    .optional()
}

/// A file stat from four columns starting at `at`.
fn stat_at(row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<FileStat> {
    Ok(FileStat {
        len: row.get::<_, i64>(at)? as u64,
        mtime_ns: row.get(at + 1)?,
        dev: row.get::<_, i64>(at + 2)? as u64,
        ino: row.get::<_, i64>(at + 3)? as u64,
    })
}

/// A summary from [`SUMMARY_COLUMNS`] starting at `at`: the fold as it was
/// left, to go on from.
fn summary_at(row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Summary> {
    let head_id: String = row.get(at)?;
    let has_head: bool = row.get(at + 1)?;
    let created: String = row.get(at + 2)?;
    let cwd: String = row.get(at + 3)?;
    let model: String = row.get(at + 4)?;
    Ok(Summary {
        // A summary reads only the head's id and that there is one; the
        // fold reads only that there is one.
        head: has_head.then(|| Head {
            id: head_id,
            at: created,
            cwd: cwd.clone(),
            model: model.clone(),
        }),
        messages: Roles {
            roles: row.get(at + 6)?,
            first_title: row.get(at + 7)?,
        },
        saved_at: row.get(at + 5)?,
        model,
        cwd,
        title: row.get(at + 8)?,
        archived: row.get(at + 9)?,
        pinned: row
            .get::<_, Option<i64>>(at + 10)?
            .map(|pinned| pinned as u64),
    })
}
