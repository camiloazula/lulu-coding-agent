//! A session's log, `<id>.jsonl`: one JSON record a line, appended and never
//! changed in place (`docs/design/sessions.md`, "How a session is stored").
//!
//! The first line is a `session` record; after it come, in the order they
//! happened, `messages` (appended from index `from`), `history` (the whole
//! conversation, replacing what came before), `title`, `archived` and
//! `pinned`. Reading replays the lines in order and skips one that does not
//! parse (a crash mid-append tears at most the last line); a writer that finds
//! the log not ending in a newline starts its line on a new one. Every append
//! takes the log's sidecar lock, `<id>.jsonl.lock`, for the length of the one
//! write. A log grown far past its conversation is rewritten compactly, in
//! one durable rename, by the session's writer (on unix only).

use std::fs::File;
use std::hash::Hasher as _;
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::Path;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// The version of the log this build writes. Bump when the shape of a record
/// or of a persisted [`model::Message`] changes incompatibly, and read the
/// older number in [`replay`].
pub(super) const LOG_VERSION: u32 = 1;

/// How long an append waits for another process's append to the same log.
const LOCK_WAIT: Duration = Duration::from_secs(2);

/// One line of the log, as it is read. `M` is how much of a message the
/// reader wants: all of it, its role and first text, or nothing.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[serde(bound(deserialize = "M: DeserializeOwned"))]
enum Record<M> {
    Session {
        #[serde(default)]
        version: u32,
        id: String,
        at: String,
        #[serde(default)]
        cwd: String,
        #[serde(default)]
        model: String,
    },
    Messages {
        at: String,
        from: usize,
        #[serde(default)]
        model: String,
        #[serde(default)]
        cwd: String,
        messages: Vec<M>,
    },
    History {
        at: String,
        #[serde(default)]
        model: String,
        #[serde(default)]
        cwd: String,
        messages: Vec<M>,
    },
    Title {
        title: Option<String>,
    },
    Archived {
        archived: bool,
    },
    Pinned {
        pinned: Option<u64>,
    },
}

/// The records a writer appends that carry no messages. A `messages` or
/// `history` record is written by [`conversation_line`] from messages already
/// serialized.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Mark<'a> {
    Session {
        version: u32,
        id: &'a str,
        at: &'a str,
        cwd: &'a str,
        model: &'a str,
    },
    Title {
        at: &'a str,
        title: Option<&'a str>,
    },
    Archived {
        at: &'a str,
        archived: bool,
    },
    Pinned {
        at: &'a str,
        pinned: Option<u64>,
    },
}

impl Mark<'_> {
    /// The record as one line of the log, newline included.
    pub(super) fn line(&self) -> Result<String, serde_json::Error> {
        let mut line = serde_json::to_string(self)?;
        line.push('\n');
        Ok(line)
    }
}

/// The scalar fields of a `messages` or `history` record, written ahead of
/// the messages themselves.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ConversationHead<'a> {
    Messages {
        at: &'a str,
        from: usize,
        model: &'a str,
        cwd: &'a str,
    },
    History {
        at: &'a str,
        model: &'a str,
        cwd: &'a str,
    },
}

/// What a save writes: the messages from `from` on (`Some`), or the whole
/// conversation as a `history` record (`None`).
pub(super) struct ConversationWrite<'a> {
    pub(super) at: &'a str,
    pub(super) model: &'a str,
    pub(super) cwd: &'a str,
    pub(super) from: Option<usize>,
    /// Each message serialized, in order: the ones written.
    pub(super) messages: &'a [String],
}

/// A `messages` or `history` record as one line of the log, newline
/// included, from messages each already serialized to a JSON object.
pub(super) fn conversation_line(
    record: &ConversationWrite<'_>,
) -> Result<String, serde_json::Error> {
    let head = match record.from {
        Some(from) => ConversationHead::Messages {
            at: record.at,
            from,
            model: record.model,
            cwd: record.cwd,
        },
        None => ConversationHead::History {
            at: record.at,
            model: record.model,
            cwd: record.cwd,
        },
    };
    let head = serde_json::to_string(&head)?;
    // The head is an object: open it again for the messages.
    let mut line = head
        .strip_suffix('}')
        .map_or_else(|| head.clone(), str::to_string);
    line.push_str(",\"messages\":[");
    line.push_str(&record.messages.join(","));
    line.push_str("]}\n");
    Ok(line)
}

/// What the `session` record says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Head {
    pub(super) id: String,
    pub(super) at: String,
    pub(super) cwd: String,
    pub(super) model: String,
}

/// What a fold keeps of the messages its records carry: every message
/// (`Vec<M>`), or only what a listing needs (`summary::Roles`).
pub(super) trait Messages {
    /// How much of one message the fold reads.
    type Item: DeserializeOwned;
    /// How many messages the log holds so far.
    fn len(&self) -> usize;
    /// Keep the first `from` messages (never more than [`Self::len`]) and
    /// append `items` after them.
    fn splice(&mut self, from: usize, items: Vec<Self::Item>);
}

impl<M: DeserializeOwned> Messages for Vec<M> {
    type Item = M;

    fn len(&self) -> usize {
        Vec::len(self)
    }

    fn splice(&mut self, from: usize, items: Vec<M>) {
        self.truncate(from);
        self.extend(items);
    }
}

/// A log folded line by line: the conversation as its records leave it, and
/// the marks. The fold can stop at any line and go on from there with the
/// lines appended after it, which is how the index reads only what a log
/// grew by; a whole log read at once is [`replay`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Fold<C> {
    /// The `session` record, `None` when the log has none that reads.
    pub(super) head: Option<Head>,
    pub(super) messages: C,
    /// When the conversation was last saved: the last `messages` or
    /// `history` record's time, else the `session` record's.
    pub(super) saved_at: Option<String>,
    /// The model and folder of the last save (the `session` record's before
    /// any).
    pub(super) model: String,
    pub(super) cwd: String,
    /// The name given, `None` when none is (or it was taken back).
    pub(super) title: Option<String>,
    pub(super) archived: bool,
    /// The pin's place as the records leave it: a `pinned` record after an
    /// `archived: true` one sets it, though the session reads as unpinned
    /// while it is archived ([`Fold::pinned_now`]).
    pub(super) pinned: Option<u64>,
}

/// A whole log replayed, every message kept as `M`.
pub(super) type Replayed<M> = Fold<Vec<M>>;

/// Replay the lines of a log in order. A line that does not parse is skipped
/// with a warning (`session` names the log in it), and so is a `messages`
/// record that starts past the messages the log holds: it is not one this log
/// can place. The pin it returns is [`Fold::pinned_now`].
pub(super) fn replay<M: DeserializeOwned>(session: &str, content: &str) -> Replayed<M> {
    let mut out = Fold::<Vec<M>>::default();
    for line in content.split('\n') {
        out.feed(session, line);
    }
    out.pinned = out.pinned_now();
    out
}

impl<C: Messages> Fold<C> {
    /// Fold one line of the log (without its newline): one that does not
    /// parse is skipped with a warning.
    pub(super) fn feed(&mut self, session: &str, line: &str) {
        if line.trim().is_empty() {
            return;
        }
        match serde_json::from_str::<Record<C::Item>>(line) {
            Ok(record) => self.apply(session, record),
            Err(error) => {
                tracing::warn!(session.id = %session, %error, "skipping a session log line that does not read");
            }
        }
    }

    /// Fold `line` only when it reads as a whole record, and say whether it
    /// did; nothing is warned. For a last line with no newline after it: one
    /// that reads is whole (a writer never adds to a line, it starts a new
    /// one), one that does not may be an append still being written.
    pub(super) fn feed_whole(&mut self, session: &str, line: &str) -> bool {
        match serde_json::from_str::<Record<C::Item>>(line) {
            Ok(record) => {
                self.apply(session, record);
                true
            }
            Err(_) => false,
        }
    }

    /// The pin as the session reads: never one while it is archived,
    /// whatever a crash left.
    pub(super) fn pinned_now(&self) -> Option<u64> {
        if self.archived {
            None
        } else {
            self.pinned
        }
    }

    fn apply(&mut self, session: &str, record: Record<C::Item>) {
        match record {
            Record::Session {
                version,
                id,
                at,
                cwd,
                model,
            } => {
                if version > LOG_VERSION {
                    tracing::warn!(
                        session.id = %session,
                        log_version = version,
                        supported_version = LOG_VERSION,
                        "session log written by a newer build; records it added may be skipped"
                    );
                }
                if self.head.is_none() {
                    self.saved_at.get_or_insert_with(|| at.clone());
                    self.model.clone_from(&model);
                    self.cwd.clone_from(&cwd);
                    self.head = Some(Head { id, at, cwd, model });
                }
            }
            Record::Messages {
                at,
                from,
                model,
                cwd,
                messages,
            } => {
                if from > self.messages.len() {
                    tracing::warn!(
                        session.id = %session,
                        from,
                        held = self.messages.len(),
                        "skipping a session log record that starts past the messages it holds"
                    );
                    return;
                }
                self.messages.splice(from, messages);
                self.saved(at, model, cwd);
            }
            Record::History {
                at,
                model,
                cwd,
                messages,
            } => {
                self.messages.splice(0, messages);
                self.saved(at, model, cwd);
            }
            Record::Title { title } => self.title = title,
            Record::Archived { archived } => {
                self.archived = archived;
                // Archiving takes the pin off there and then: a crash before
                // its `pinned: null` must not bring the pin back on a restore.
                if archived {
                    self.pinned = None;
                }
            }
            Record::Pinned { pinned } => self.pinned = pinned,
        }
    }

    fn saved(&mut self, at: String, model: String, cwd: String) {
        self.saved_at = Some(at);
        if !model.is_empty() {
            self.model = model;
        }
        if !cwd.is_empty() {
            self.cwd = cwd;
        }
    }
}

/// What a writer keeps of a log for a session it holds: whether the log has
/// its `session` record, and a digest of each message it holds, in order. A
/// save appends from the first message that differs. The digests are stable
/// within one process, which is all they need.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogTip {
    pub(super) has_head: bool,
    pub(super) digests: Vec<u64>,
}

/// The digest of one serialized message.
pub(super) fn digest(message: &str) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    hasher.write(message.as_bytes());
    hasher.finish()
}

/// The tip of a log, replayed from its text. Each message is digested as
/// this build serializes it, so a message written by this build matches the
/// same message saved again.
pub(super) fn tip_of(session: &str, content: &str) -> LogTip {
    let replayed = replay::<serde_json::Value>(session, content);
    let digests = replayed
        .messages
        .into_iter()
        .map(
            |value| match serde_json::from_value::<model::Message>(value.clone()) {
                Ok(message) => digest(&serde_json::to_string(&message).unwrap_or_default()),
                Err(_) => digest(&value.to_string()),
            },
        )
        .collect();
    LogTip {
        has_head: replayed.head.is_some(),
        digests,
    }
}

/// Open the log at `path` to append to it, owner-only (`0600`), never
/// through a link at `path`. With `create` a missing log is made; without,
/// a missing log is [`std::io::ErrorKind::NotFound`].
fn open_log(path: &Path, create: bool) -> std::io::Result<File> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(std::io::Error::other(
                "the session log is a link; it is not followed",
            ))
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && create => {}
        Err(error) => return Err(error),
    }
    let mut options = std::fs::OpenOptions::new();
    // Read too: a writer reads the last byte (and a rewrite the whole log)
    // through it.
    options.read(true).append(true).create(create);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(0o600);
        let file = options.open(path)?;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        Ok(file)
    }
    #[cfg(not(unix))]
    {
        options.open(path)
    }
}

/// The sidecar every append to the log at `path` takes first,
/// `<id>.jsonl.lock`, as a trace record's writes take `<id>.trace.lock`: the
/// log itself is never locked, so a reader is never blocked by an append (on
/// a platform whose file locks are mandatory) and an append always opens the
/// file at the path, a compacting rewrite's included.
pub(super) fn append_lock_path(path: &Path) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".lock");
    std::path::PathBuf::from(name)
}

/// Take the append sidecar of the log at `path`, waiting up to [`LOCK_WAIT`]
/// for another append, and checked to still be the file at its path (one
/// removed under a waiting append is never trusted). A wait that runs out is
/// [`std::io::ErrorKind::WouldBlock`]: the log is busy.
fn lock_for_append(path: &Path) -> std::io::Result<File> {
    let sidecar = append_lock_path(path);
    super::lock::take_opened(&sidecar, LOCK_WAIT, || {
        secure_storage::open_private_lock(&sidecar)
    })?
    .ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "the session log is held by another writer",
        )
    })
}

/// Unlink the append sidecar of the log at `path`, `held` by the caller,
/// when the log is still absent: a log made meanwhile keeps its sidecar.
fn unlink_sidecar_held(path: &Path, held: File) {
    if std::fs::symlink_metadata(path).is_err() {
        let _ = std::fs::remove_file(append_lock_path(path));
    }
    drop(held);
}

/// Remove the append sidecar of the log at `path` once the log is gone:
/// taken first (waiting as an append does), and unlinked only while held and
/// only while the log is still absent.
pub(super) fn remove_sidecar_if_no_log(path: &Path) {
    if !append_lock_path(path).exists() {
        return;
    }
    if let Ok(held) = lock_for_append(path) {
        unlink_sidecar_held(path, held);
    }
}

/// The log as an append sees it, its append sidecar held.
pub(super) struct Locked<'a> {
    file: &'a mut File,
    /// Where the log is, for a rewrite.
    pub(super) path: &'a Path,
    /// How many bytes the log held when the sidecar was taken.
    pub(super) len: u64,
}

impl Locked<'_> {
    /// The whole log as text, read through the open handle.
    pub(super) fn read(&mut self) -> std::io::Result<String> {
        self.file.seek(SeekFrom::Start(0))?;
        let mut bytes = Vec::new();
        self.file.read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Replace the whole log with `content`, its sidecar still held: written
    /// to a temporary file beside it, flushed to disk, renamed over the log
    /// and the directory flushed, so a crash leaves the old log or the new
    /// one, whole. The next append opens the new file by its path.
    pub(super) fn rewrite(&mut self, content: &str) -> std::io::Result<()> {
        write_durably(self.path, content.as_bytes())
    }
}

/// Write `bytes` over `path` through an owner-only temporary file
/// (`<name>.<pid>-<nanos>-<n>.tmp`) that reaches the disk before it is renamed
/// into place, and (on unix) flush the directory so the rename does too.
fn write_durably(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let n = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{}-{nanos}-{n}.tmp", std::process::id()));
    let temporary = std::path::PathBuf::from(name);
    let written = (|| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
        return written;
    }
    // The rename is done: a file system that cannot flush a directory
    // (`EINVAL`, `ENOTSUP`) still has it.
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        match File::open(dir)?.sync_all() {
            Ok(()) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::Unsupported | std::io::ErrorKind::InvalidInput
                ) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Append to the log at `path` under its append sidecar: `build` is shown the
/// log and returns the text to write (whole lines, or nothing) and what the
/// append returns. The text starts on a line of its own when the log ends
/// inside one, as a write cut short leaves it. The log is opened by its path
/// once the sidecar is held, so no line lands on a file a rewrite or a delete
/// took away; a log removed (`create` false) is
/// [`std::io::ErrorKind::NotFound`].
pub(super) fn append<T>(
    path: &Path,
    create: bool,
    build: impl FnOnce(&mut Locked<'_>) -> std::io::Result<(String, T)>,
) -> std::io::Result<T> {
    if !create && std::fs::symlink_metadata(path).is_err() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no session log",
        ));
    }
    let held = lock_for_append(path)?;
    let mut file = match open_log(path, create) {
        Ok(file) => file,
        // Removed while the lock was taken: the sidecar goes with it.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            unlink_sidecar_held(path, held);
            return Err(error);
        }
        Err(error) => return Err(error),
    };
    let len = file.metadata()?.len();
    let torn = len > 0 && {
        file.seek(SeekFrom::End(-1))?;
        let mut last = [0u8; 1];
        file.read_exact(&mut last)?;
        last[0] != b'\n'
    };
    let (text, out) = build(&mut Locked {
        file: &mut file,
        path,
        len,
    })?;
    if !text.is_empty() {
        let mut written = String::with_capacity(text.len() + 1);
        if torn {
            written.push('\n');
        }
        written.push_str(&text);
        file.write_all(written.as_bytes())?;
        file.flush()?;
    }
    Ok(out)
}

/// The text of the log at `path`, never through a link; `None` when there is
/// none or it cannot be read.
pub(super) fn read(path: &Path) -> Option<String> {
    let metadata = std::fs::symlink_metadata(path).ok()?;
    if metadata.file_type().is_symlink() {
        return None;
    }
    std::fs::read(path)
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}
