use capabilities_core::{tidy_title, SessionMeta};
use chrono::Utc;
use model::{normalize_messages_default, Message};
use serde::de::IgnoredAny;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SessionError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("session not found: {0}")]
    NotFound(String),
    #[error("invalid session id: {0}")]
    InvalidId(String),
    /// Another holder has the session's writer lock.
    #[error("session {0} is held by another writer")]
    Busy(String),
    #[error("session lock does not match this store and id")]
    LockMismatch,
}

/// Session logs rooted at one directory: `<dir>/<id>.jsonl`, owner-only, with
/// each session's writer lock `<id>.lock` and trace record `<id>.trace`
/// beside it, and the index of them all, `index.sqlite`.
///
/// This is the file backend of the memory capability, which owns session
/// identity, which locks it holds, and the workspace-local layout. The store
/// knows nothing about workspaces: it keeps the logs, the writer locks, an
/// index of what a list says about each log (rebuilt from the logs whenever
/// it is behind or unusable), and a size bound on how many logs it keeps.
#[derive(Clone, Debug)]
pub struct SessionStore {
    dir: PathBuf,
    index: Index,
}

/// A session removed from the store. `cwd` is the workspace root it last
/// saved from, present only when its log names the id it was stored under,
/// so a caller never cleans up another session's workspace state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovedTranscript {
    pub id: String,
    pub cwd: Option<String>,
}

/// The time of a record: now, as RFC 3339.
fn now() -> String {
    Utc::now().to_rfc3339()
}

/// The last pin place this process gave.
static LAST_PIN: AtomicU64 = AtomicU64::new(0);

/// A pin's place: the time it was pinned, in milliseconds since the epoch.
/// Within one process each pin is placed after the one before, even in the
/// same millisecond, so pins made one after another keep their order; pins of
/// one instant in two processes tie, and sort by id.
fn pin_place() -> u64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or_default();
    let last = LAST_PIN
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |last| {
            Some(now.max(last.saturating_add(1)))
        })
        .unwrap_or(now);
    now.max(last.saturating_add(1))
}

impl SessionStore {
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self {
            index: Index::new(&dir),
            dir,
        }
    }

    /// A store with no index: every list replays the logs, as a store whose
    /// index cannot be used does.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn without_index(dir: PathBuf) -> Self {
        Self {
            index: Index::off(),
            dir,
        }
    }

    /// The directory holding the logs.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Take the writer lock of `session_id`, waiting up to [`WRITER_WAIT`] (a
    /// prune holds one for a moment while it checks a session). `None` when
    /// another holder still has it: another process, or another handle of
    /// this one.
    /// What a holder knew about the log (its [`LogTip`]) is stale once the
    /// lock is taken again.
    pub async fn lock(&self, session_id: &str) -> Result<Option<SessionLock>, SessionError> {
        prepare_session_dir(&self.dir).await?;
        lock::take(&self.dir, session_id, WRITER_WAIT).await
    }

    /// Claim `session_id` for a new session: its writer lock, taken while no
    /// log is saved under it. `None` when another creator holds the lock or a
    /// log is already saved under the id.
    pub async fn claim_id(&self, session_id: &str) -> Result<Option<SessionLock>, SessionError> {
        let Some(lock) = self.lock(session_id).await? else {
            return Ok(None);
        };
        if tokio::fs::try_exists(log_path_in(&self.dir, session_id)?).await? {
            return Ok(None);
        }
        Ok(Some(lock))
    }

    /// Save `messages` as the conversation of `session_id`, whose writer lock
    /// `lock` is: append only what the log does not hold yet. `tip` is what
    /// the holder knew of the log (`None` replays it once); the returned tip
    /// is the log's after the save, for the next. The save appends a
    /// `messages` record from the first message that differs from what the
    /// log holds (a `/retry` or an edit writes only the changed tail), and the
    /// whole conversation as `history` only when not even the first message
    /// matches (a compaction). A log grown past twice its compact size, and
    /// past [`REWRITE_FLOOR`], is rewritten compactly instead.
    #[tracing::instrument(
        skip(self, messages, lock, tip),
        fields(
            session.model = %model_name,
            session.message_count = messages.len(),
        ),
    )]
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    pub async fn save(
        &self,
        lock: &SessionLock,
        messages: &[Message],
        model_name: &str,
        cwd: &str,
        session_id: &str,
        tip: Option<LogTip>,
    ) -> Result<LogTip, SessionError> {
        if lock.dir != self.dir || lock.id != session_id {
            return Err(SessionError::LockMismatch);
        }
        prepare_session_dir(&self.dir).await?;
        let path = log_path_in(&self.dir, session_id)?;
        // Serializing a plain `Message` is infallible in practice; a genuine
        // failure surfaces as a save error rather than a dropped message.
        let serialized = messages
            .iter()
            .map(serde_json::to_string)
            .collect::<Result<Vec<String>, _>>()?;
        let (id, model, cwd) = (
            session_id.to_string(),
            model_name.to_string(),
            cwd.to_string(),
        );
        // Kept alive until the write settles, should the waiter be cancelled.
        let held = lock.clone();
        let index = self.index.clone();
        tokio::task::spawn_blocking(move || {
            // With nothing known of the log, it is read before the append
            // lock is taken, never under it: under it only a log that grew
            // since is read again.
            let learned = if let Some(tip) = tip {
                Learned::Kept(tip)
            } else {
                let content = log::read(&path).unwrap_or_default();
                Learned::Read(log::tip_of(&id, &content), content.len() as u64)
            };
            let tip = log::append(&path, true, |log| {
                write_conversation(log, &id, &model, &cwd, &serialized, learned)
            });
            drop(held);
            // The index is told, never asked: a save never fails for it.
            if tip.is_ok() {
                index.note(&id);
            }
            tip
        })
        .await
        .map_err(std::io::Error::other)?
        .map_err(|error| busy_or_io(error, session_id))
    }

    /// Saved sessions, most recently saved first (the last `messages` or
    /// `history` record's time), at most `limit`: from the index, brought up
    /// to the logs first, else by replaying the logs.
    pub async fn list(&self, limit: usize) -> Vec<SessionMeta> {
        if limit == 0 {
            return Vec::new();
        }
        let store = self.clone();
        tokio::task::spawn_blocking(move || match store.index.list(limit) {
            Ok(summaries) => summaries.iter().filter_map(summary::meta_of).collect(),
            Err(Off) => list_replaying(&store.dir, limit),
        })
        .await
        .unwrap_or_default()
    }

    /// Name the session `session_id` (see
    /// [`capabilities_core::SessionMemory::set_title`]): a `title` record
    /// appended to its log, so naming neither rewrites the conversation nor
    /// moves the session in the list. Needs no writer lock.
    pub async fn set_title(&self, session_id: &str, title: &str) -> Result<(), SessionError> {
        let title = tidy_title(title);
        self.mark(session_id, false, move |_| {
            let at = now();
            Ok(log::Mark::Title {
                at: &at,
                title: title.as_deref(),
            }
            .line()?)
        })
        .await
    }

    /// Put the session `session_id` away or take it back (see
    /// [`capabilities_core::SessionMemory::set_archived`]): an `archived`
    /// record, and after one that archives, `pinned: null`, so a crash between
    /// the two leaves it archived and unpinned. Needs no writer lock.
    pub async fn set_archived(&self, session_id: &str, archived: bool) -> Result<(), SessionError> {
        self.mark(session_id, false, move |_| {
            let at = now();
            let mut text = log::Mark::Archived { at: &at, archived }.line()?;
            if archived {
                text.push_str(
                    &log::Mark::Pinned {
                        at: &at,
                        pinned: None,
                    }
                    .line()?,
                );
            }
            Ok(text)
        })
        .await
    }

    /// Pin the session `session_id` or take its pin off (see
    /// [`capabilities_core::SessionMemory::set_pinned`]). A pin's place is the
    /// time it was pinned, so pinning reads no other session. Pinning a pinned
    /// session leaves its place; pinning an archived one takes it out of the
    /// archive. Needs no writer lock.
    pub async fn set_pinned(&self, session_id: &str, pinned: bool) -> Result<(), SessionError> {
        let id = session_id.to_string();
        self.mark(session_id, true, move |content| {
            let state = log::replay::<IgnoredAny>(&id, content);
            let at = now();
            let mut text = String::new();
            if !pinned {
                if state.pinned.is_some() {
                    text = log::Mark::Pinned {
                        at: &at,
                        pinned: None,
                    }
                    .line()?;
                }
                return Ok(text);
            }
            if state.archived {
                text.push_str(
                    &log::Mark::Archived {
                        at: &at,
                        archived: false,
                    }
                    .line()?,
                );
            }
            if state.pinned.is_none() {
                text.push_str(
                    &log::Mark::Pinned {
                        at: &at,
                        pinned: Some(pin_place()),
                    }
                    .line()?,
                );
            }
            Ok(text)
        })
        .await
    }

    /// Append what `build` makes of the log's text (read only when `read`:
    /// naming and archiving read nothing) to the saved session `session_id`,
    /// under the log's append lock. [`SessionError::NotFound`] when no log is
    /// saved under the id, or it was removed before the append.
    async fn mark(
        &self,
        session_id: &str,
        read: bool,
        build: impl FnOnce(&str) -> Result<String, SessionError> + Send + 'static,
    ) -> Result<(), SessionError> {
        // An id that cannot name a log names no saved session.
        if !self.contains(session_id) {
            return Err(SessionError::NotFound(session_id.to_string()));
        }
        let path = log_path_in(&self.dir, session_id)?;
        let id = session_id.to_string();
        let index = self.index.clone();
        tokio::task::spawn_blocking(move || {
            let mut failed = None;
            let appended = log::append(&path, false, |log| {
                let content = if read { log.read()? } else { String::new() };
                match build(&content) {
                    Ok(text) => Ok((text, ())),
                    Err(error) => {
                        failed = Some(error);
                        Ok((String::new(), ()))
                    }
                }
            });
            match (appended, failed) {
                (_, Some(error)) => Err(error),
                (Err(error), None) if error.kind() == std::io::ErrorKind::NotFound => {
                    Err(SessionError::NotFound(id))
                }
                (Err(error), None) => Err(busy_or_io(error, &id)),
                (Ok(()), None) => {
                    index.note(&id);
                    Ok(())
                }
            }
        })
        .await
        .map_err(std::io::Error::other)?
    }

    /// The pinned sessions, in pin order (a tie by id), however long ago each
    /// was saved: from the index, else by replaying the logs.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub async fn pinned(&self) -> Vec<SessionMeta> {
        let store = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut out: Vec<SessionMeta> = match store.index.pinned() {
                Ok(summaries) => summaries.iter().filter_map(summary::meta_of).collect(),
                Err(Off) => scan_logs(&store.dir)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|log| summary::summarize_path(&log.path))
                    .filter_map(|summary| summary::meta_of(&summary))
                    .filter(|meta| meta.pinned.is_some())
                    .collect(),
            };
            out.sort_by(|a, b| (a.pinned, &a.id).cmp(&(b.pinned, &b.id)));
            out
        })
        .await
        .unwrap_or_default()
    }

    /// What the log saved under `session_id` says about it, that one log
    /// brought up to date in the index (else replayed). `None` when none is
    /// saved or it cannot be read.
    pub async fn meta(&self, session_id: &str) -> Option<SessionMeta> {
        self.summary(session_id)
            .await
            .as_ref()
            .and_then(summary::meta_of)
    }

    /// The summary of the log saved under `session_id`, off the reactor.
    async fn summary(&self, session_id: &str) -> Option<Summary> {
        let store = self.clone();
        let id = session_id.to_string();
        tokio::task::spawn_blocking(move || store.summary_blocking(&id))
            .await
            .ok()
            .flatten()
    }

    /// The summary of the log saved under `session_id`: its row in the
    /// index, brought up to date, else the log replayed. `None` when none is
    /// saved or it cannot be read.
    fn summary_blocking(&self, session_id: &str) -> Option<Summary> {
        let path = log_path_in(&self.dir, session_id).ok()?;
        self.index
            .summary(session_id)
            .unwrap_or_else(|Off| summary::summarize_path(&path))
    }

    // `level = "debug"`: load runs at startup / on session-switch, outside any
    // `session.turn` span, so at info it would surface as its own orphan root
    // trace in the OTLP backend.
    #[tracing::instrument(
        level = "debug",
        skip(self),
        fields(
            session.id = %session_id,
            session.message_count = tracing::field::Empty,
        ),
    )]
    pub async fn load(&self, session_id: &str) -> Result<Vec<Message>, SessionError> {
        load_session_in(&self.dir, session_id).await
    }

    /// Remove the session `session_id`: its log, its trace record and its
    /// writer lock. `held` is the lock when the caller holds it; without it
    /// the lock is taken for the removal, waiting up to [`LOCK_WAIT`] for a
    /// holder's save to settle, and [`SessionError::Busy`] says another
    /// holder still has it. `None` when no log was saved.
    pub async fn delete(
        &self,
        session_id: &str,
        held: Option<SessionLock>,
    ) -> Result<Option<RemovedTranscript>, SessionError> {
        let path = log_path_in(&self.dir, session_id)?;
        if let Some(lock) = &held {
            if lock.dir != self.dir || lock.id != session_id {
                return Err(SessionError::LockMismatch);
            }
        }
        if !tokio::fs::try_exists(&path).await? {
            if held.is_some() {
                // A claim never saved: its lock file goes with it.
                let _ = tokio::fs::remove_file(lock::lock_path_in(&self.dir, session_id)?).await;
            }
            return Ok(None);
        }
        let lock_path = lock::lock_path_in(&self.dir, session_id)?;
        let lock = if let Some(lock) = held {
            lock
        } else {
            let lock = lock::take(&self.dir, session_id, LOCK_WAIT)
                .await?
                .ok_or_else(|| SessionError::Busy(session_id.to_string()))?;
            // Another delete may have taken the session while this one
            // waited: nothing to remove, and the lock file this take may
            // have made (the other removed the one it waited on) goes,
            // removed while held, as a delete removes it.
            if !tokio::fs::try_exists(&path).await? {
                let _ = tokio::fs::remove_file(&lock_path).await;
                return Ok(None);
            }
            lock
        };
        let cwd = recorded_cwd(self.summary(session_id).await, session_id);
        let removed = delete_session_record(&path, session_id, cwd, true).await?;
        self.forget(session_id).await;
        drop(lock);
        Ok(removed)
    }

    /// Drop the index's row of a session removed, off the reactor.
    async fn forget(&self, session_id: &str) {
        let index = self.index.clone();
        let id = session_id.to_string();
        let _ = tokio::task::spawn_blocking(move || index.forget(&id)).await;
    }

    /// Whether a log is saved under `session_id`. Synchronous so a blocking
    /// sweep can ask it.
    #[must_use]
    pub fn contains(&self, session_id: &str) -> bool {
        log_path_in(&self.dir, session_id).is_ok_and(|path| path.exists())
    }

    /// Keep only the newest logs, removing the rest (never a pinned one, nor
    /// one whose writer lock is held), and remove the lock files with no log
    /// that nobody holds. Returns what was removed so the caller can remove
    /// the matching workspace state. Best-effort: failures are skipped, never
    /// reported.
    pub async fn prune(&self) -> Vec<RemovedTranscript> {
        prune_sessions(self).await
    }
}

/// The workspace root a session last saved from, from its log's summary:
/// only when the log names the id it is stored under, so a caller never
/// removes another session's workspace state.
fn recorded_cwd(summary: Option<Summary>, session_id: &str) -> Option<String> {
    summary
        .filter(|summary| summary::head_id(summary) == session_id)
        .map(|summary| summary.cwd)
        .filter(|cwd| !cwd.is_empty())
}

/// What a save knows of the log before it takes the append lock.
enum Learned {
    /// Kept from the holder's last save.
    Kept(LogTip),
    /// Read just now, from a log of this many bytes.
    Read(LogTip, u64),
}

/// An I/O error of a log write, an append lock that stayed busy saying so.
fn busy_or_io(error: std::io::Error, session_id: &str) -> SessionError {
    if error.kind() == std::io::ErrorKind::WouldBlock {
        SessionError::Busy(session_id.to_string())
    } else {
        SessionError::Io(error)
    }
}

/// How long taking a writer lock (to reserve, open or save) waits for
/// another holder before the session is busy: long enough that a prune's
/// brief look is never taken for a session open elsewhere.
const WRITER_WAIT: Duration = Duration::from_millis(250);

/// How long a delete waits for another holder's save to settle before it
/// says the session is busy.
const LOCK_WAIT: Duration = Duration::from_secs(2);

/// A log is rewritten compactly only once it is past this many bytes (and
/// past twice its compact size): small logs are never rewritten.
pub const REWRITE_FLOOR: u64 = 256 * 1024;

/// The append of a save, the log's lock held: the `session` record when the
/// log has none that reads, then only what the log does not hold. A log grown
/// past twice its compact size and past [`REWRITE_FLOOR`] is rewritten
/// compactly instead, in one atomic rename.
fn write_conversation(
    log: &mut log::Locked<'_>,
    id: &str,
    model: &str,
    cwd: &str,
    messages: &[String],
    learned: Learned,
) -> std::io::Result<(String, LogTip)> {
    let tip = match learned {
        _ if log.len == 0 => LogTip::default(),
        Learned::Kept(tip) => tip,
        Learned::Read(tip, len) if len == log.len => tip,
        // It grew between the read and the lock: read again.
        Learned::Read(..) => log::tip_of(id, &log.read()?),
    };
    let digests: Vec<u64> = messages
        .iter()
        .map(|message| log::digest(message))
        .collect();
    let common = tip
        .digests
        .iter()
        .zip(&digests)
        .take_while(|(held, new)| held == new)
        .count();
    let at = now();
    let mut text = String::new();
    if !tip.has_head {
        text.push_str(&head_line(id, &at, cwd, model)?);
    }
    let unchanged = common == tip.digests.len() && common == digests.len();
    if !unchanged {
        // Not even the first message matches what the log holds: the whole
        // conversation; else what follows the messages both share.
        let from = (common > 0 || tip.digests.is_empty()).then_some(common);
        text.push_str(&log::conversation_line(&log::ConversationWrite {
            at: &at,
            model,
            cwd,
            from,
            messages: &messages[from.unwrap_or(0)..],
        })?);
    }
    let after = LogTip {
        has_head: true,
        digests,
    };
    let grown = log.len + text.len() as u64;
    // What a compact log of this conversation weighs, near enough to decide
    // whether reading the log to rewrite it is worth it.
    let conversation: u64 = messages
        .iter()
        .map(|message| message.len() as u64 + 1)
        .sum();
    // Only on unix: elsewhere a log is not compacted.
    if cfg!(unix) && grown > REWRITE_FLOOR && grown > 2 * (conversation + 1024) {
        let compact = compact_log(id, &log.read()?, &at, model, cwd, messages)?;
        if grown > 2 * compact.len() as u64 {
            log.rewrite(&compact)?;
            return Ok((String::new(), after));
        }
    }
    Ok((text, after))
}

/// A `session` record for a log that has none.
fn head_line(id: &str, at: &str, cwd: &str, model: &str) -> Result<String, serde_json::Error> {
    log::Mark::Session {
        version: log::LOG_VERSION,
        id,
        at,
        cwd,
        model,
    }
    .line()
}

/// The log `content` written compactly: its `session` record, the marks it
/// holds now (name, archive, pin), and `messages` as one `history` record.
fn compact_log(
    id: &str,
    content: &str,
    at: &str,
    model: &str,
    cwd: &str,
    messages: &[String],
) -> std::io::Result<String> {
    let replayed = log::replay::<IgnoredAny>(id, content);
    let mut out = match &replayed.head {
        Some(head) => head_line(&head.id, &head.at, &head.cwd, &head.model)?,
        None => head_line(id, at, cwd, model)?,
    };
    if let Some(title) = replayed.title.as_deref() {
        out.push_str(
            &log::Mark::Title {
                at,
                title: Some(title),
            }
            .line()?,
        );
    }
    if replayed.archived {
        out.push_str(&log::Mark::Archived { at, archived: true }.line()?);
    }
    if let Some(pinned) = replayed.pinned {
        out.push_str(
            &log::Mark::Pinned {
                at,
                pinned: Some(pinned),
            }
            .line()?,
        );
    }
    out.push_str(&log::conversation_line(&log::ConversationWrite {
        at,
        model,
        cwd,
        from: None,
        messages,
    })?);
    Ok(out)
}

/// Best-effort tighten of Unix permissions; a no-op on other platforms and
/// silently ignored on error (a failed `chmod` must never fail a write).
#[cfg_attr(
    not(unix),
    expect(clippy::unused_async, reason = "only Unix has a mode to set")
)]
async fn set_mode(path: &Path, mode: u32) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).await;
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
    }
}

mod index;
mod lock;
mod log;
mod retention;
mod scan;
mod summary;
mod trace;

use index::{Index, Off};
pub use lock::SessionLock;
pub use log::LogTip;
use retention::{delete_session_record, prune_sessions};
use scan::scan_logs;
use summary::Summary;
use trace::{is_trace_leftover, trace_file_path_in, trace_lock_path_in};
pub use trace::{TRACE_MAX_BYTES, TRACE_MAX_TURNS};

/// Build the on-disk path of a session's log, rejecting anything that could
/// escape the sessions directory. Minted ids are alnum/`-`/`_` only, but
/// `load`/`delete`/resume can be handed an id from the CLI or another session
/// file, so a `..` or `/` in the id must never be joined into a path verbatim.
fn log_path_in(dir: &Path, session_id: &str) -> Result<PathBuf, SessionError> {
    if !is_valid_session_id(session_id) {
        return Err(SessionError::InvalidId(session_id.to_string()));
    }
    Ok(dir.join(format!("{session_id}.jsonl")))
}

#[cfg(test)]
fn log_path(session_id: &str) -> Result<PathBuf, SessionError> {
    log_path_in(Path::new("sessions"), session_id)
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn is_valid_session_id(session_id: &str) -> bool {
    !session_id.is_empty()
        && session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

async fn prepare_session_dir(dir: &Path) -> Result<(), SessionError> {
    tokio::fs::create_dir_all(dir).await?;
    // Lock the dir down on every save/lock so a dir created by an older build
    // (default 0755) is retroactively tightened, not just freshly made.
    set_mode(dir, 0o700).await;
    Ok(())
}

/// The list without the index: every log replayed (a modified time says
/// nothing sure about a log's last save, and this path is rare), in the
/// index's order ([`summary::list_order`]).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn list_replaying(dir: &Path, limit: usize) -> Vec<SessionMeta> {
    if limit == 0 {
        return Vec::new();
    }
    let mut out: Vec<(Option<i64>, String, SessionMeta)> = Vec::new();
    for file in scan_logs(dir).unwrap_or_default() {
        let Some(summary) = summary::summarize_path(&file.path) else {
            continue;
        };
        let Some(meta) = summary::meta_of(&summary) else {
            continue;
        };
        let saved = summary::saved_ns(summary.saved_at.as_deref());
        out.push((saved, file.id, meta));
    }
    out.sort_by(|(a, a_file, a_meta), (b, b_file, b_meta)| {
        summary::list_order((*a, &a_meta.id, a_file), (*b, &b_meta.id, b_file))
    });
    out.into_iter()
        .take(limit)
        .map(|(_, _, meta)| meta)
        .collect()
}

async fn load_session_in(dir: &Path, session_id: &str) -> Result<Vec<Message>, SessionError> {
    let path = log_path_in(dir, session_id)?;
    let content = match tokio::fs::read(&path).await {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(SessionError::NotFound(session_id.to_string()))
        }
        Err(error) => return Err(error.into()),
    };
    let replayed = log::replay::<serde_json::Value>(session_id, &content);
    let messages = decode_session_messages(session_id, replayed.messages);
    tracing::Span::current().record("session.message_count", messages.len());
    Ok(messages)
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn decode_session_messages(session_id: &str, values: Vec<serde_json::Value>) -> Vec<Message> {
    let total = values.len();
    let messages: Vec<Message> = values
        .into_iter()
        .filter_map(|v| match serde_json::from_value(v) {
            Ok(m) => Some(m),
            Err(e) => {
                tracing::warn!(session.id = %session_id, error = %e, "skipping unreadable message in session log");
                None
            }
        })
        .collect();
    if messages.len() < total {
        tracing::warn!(
            session.id = %session_id,
            dropped = total - messages.len(),
            total,
            "session loaded with missing messages — log shape predates this build"
        );
    }
    normalize_messages_default(messages)
}

#[cfg(test)]
mod tests;
