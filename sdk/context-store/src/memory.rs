//! The session-memory resource: who a session is, where its transcript lives,
//! and where its workspace-local state (spills, artifacts, events journal)
//! lives on disk.
//!
//! One capability contributes the [`SessionMemory`] implementation (see
//! `Capability::provide`); the bundle rejects a second
//! contributor. Everything else that touches a session's files — the agent's
//! spill writer, the events journal, grounding's spill checks, the agent's
//! deliverable spill, and the frontends' session pickers — reaches them through
//! that resource and its [`SessionLayout`], never through a path constant.

use std::fmt;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};

use async_trait::async_trait;
use model::{Message, Role};

use crate::spill::is_safe_session_id;

/// One saved session, as a session list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionMeta {
    pub id: String,
    /// When the transcript was last saved (RFC 3339).
    pub timestamp: String,
    /// The model label recorded at the last save.
    pub model: String,
    /// The workspace root the session ran in.
    pub cwd: String,
    /// How many user turns the transcript holds.
    pub turns: usize,
    /// What a list row calls the session: the title it was given
    /// ([`SessionMemory::set_title`]), else the first line of the first user
    /// message.
    pub title: Option<String>,
    /// Whether the session was put away ([`SessionMemory::set_archived`]).
    /// A listing reports it and does not filter on it: each frontend leaves
    /// archived sessions out of the list it shows, or shows them alone.
    pub archived: bool,
    /// Where the session is in the pinned order
    /// ([`SessionMemory::set_pinned`]): a pin made earlier is lower, and a
    /// pin keeps its place until it is taken off. `None` when it is not
    /// pinned; an archived session never is.
    pub pinned: Option<u64>,
}

/// The most characters a session's title keeps; more is cut and marked with
/// `…`.
pub const TITLE_MAX_CHARS: usize = 80;

/// `words` as a session's title: whitespace folded to single spaces, cut at
/// [`TITLE_MAX_CHARS`] with `…`. `None` when nothing is left, which is how a
/// title is taken back.
#[must_use]
pub fn tidy_title(words: &str) -> Option<String> {
    let folded = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if folded.is_empty() {
        return None;
    }
    let mut title: String = folded.chars().take(TITLE_MAX_CHARS).collect();
    if folded.chars().count() > TITLE_MAX_CHARS {
        title.push('…');
    }
    Some(title)
}

/// How many of the newest sessions [`SessionMemory::search_transcripts`]
/// reads.
pub const SEARCH_SCOPE: usize = 200;
/// How many characters of a transcript's text a search reads.
const SEARCH_TEXT: usize = 100_000;
/// How much of the text around a match a quote keeps, before and after it.
const QUOTE_AROUND: (usize, usize) = (8, 56);

/// A session whose transcript holds the words searched for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptHit {
    pub meta: SessionMeta,
    /// The words around the first match, on one line.
    pub quote: String,
    /// Where the match is in [`Self::quote`], in bytes: what a frontend marks.
    pub matched: Range<usize>,
}

/// The words around a match, and where the match is in them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    /// The text around the match, on one line.
    pub text: String,
    /// The match in [`Self::text`], in bytes.
    pub matched: Range<usize>,
}

/// Append `piece` to `out` with each run of whitespace as one space, none at
/// the start (the first `lead` bytes of `out` are a mark, not text) and none at
/// the end (`pending` holds a space back until more text comes). Returns where
/// `piece`'s first character landed in `out`.
fn push_collapsed(
    out: &mut String,
    lead: usize,
    piece: &[char],
    pending: &mut bool,
) -> Option<usize> {
    let mut first = None;
    for ch in piece {
        if ch.is_whitespace() {
            *pending = out.len() > lead;
            continue;
        }
        if std::mem::take(pending) {
            out.push(' ');
        }
        first.get_or_insert(out.len());
        out.push(*ch);
    }
    first
}

/// The text around the first place `query` (any case) is in `text`, on one
/// line and cut at whole words, with `…` where it was cut, and where the match
/// is in it; `None` when it is not there or `query` is blank. This is the one
/// matcher: a frontend marks [`Quote::matched`] and finds nothing again.
#[must_use]
pub fn quote_around(text: &str, query: &str) -> Option<Quote> {
    let query: Vec<char> = query.trim().chars().flat_map(char::to_lowercase).collect();
    if query.is_empty() {
        return None;
    }
    let chars: Vec<char> = text.chars().collect();
    let lower: Vec<char> = chars
        .iter()
        .map(|ch| ch.to_lowercase().next().unwrap_or(*ch))
        .collect();
    let first =
        (0..=lower.len().checked_sub(query.len())?).find(|at| lower[*at..].starts_with(&query))?;
    let last = first + query.len() - 1;
    let mut from = first.saturating_sub(QUOTE_AROUND.0);
    let mut to = (last + 1 + QUOTE_AROUND.1).min(chars.len());
    if from > 0 {
        if let Some(space) = chars[from..first].iter().position(|ch| ch.is_whitespace()) {
            from += space + 1;
        }
    }
    if to < chars.len() {
        if let Some(space) = chars[last + 1..to]
            .iter()
            .rposition(|ch| ch.is_whitespace())
        {
            to = last + 1 + space;
        }
    }
    let mut said = String::new();
    if from > 0 {
        said.push('…');
    }
    let lead = said.len();
    let mut pending = false;
    push_collapsed(&mut said, lead, &chars[from..first], &mut pending);
    let start =
        push_collapsed(&mut said, lead, &chars[first..=last], &mut pending).unwrap_or(said.len());
    let end = said.len();
    push_collapsed(&mut said, lead, &chars[last + 1..to], &mut pending);
    if to < chars.len() {
        said.push('…');
    }
    Some(Quote {
        text: said,
        matched: start..end,
    })
}

/// What you and the assistant wrote in `messages`, one message a line,
/// cut at the characters a search reads.
fn spoken_text(messages: &[Message]) -> String {
    let mut text = String::new();
    for message in messages {
        if !matches!(message.role, Role::User | Role::Assistant) {
            continue;
        }
        let said = message.text_content();
        if said.is_empty() {
            continue;
        }
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&said);
        if text.chars().count() >= SEARCH_TEXT {
            return text.chars().take(SEARCH_TEXT).collect();
        }
    }
    text
}

/// The version of a session's trace record ([`TraceLine`]) this build writes
/// and reads: a line of another version is passed over.
pub const TRACE_VERSION: u32 = 1;

/// One line of a session's trace record (`docs/design/sessions.md`, "What
/// a turn did is kept beside the transcript"): the record of what each turn
/// ran, kept by the memory capability beside the transcript so a saved
/// session shows its steps. Memory owns this envelope; what a turn's `body`
/// holds is the agent's, and memory never reads it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub struct TraceLine {
    /// [`TRACE_VERSION`].
    pub v: u32,
    #[serde(flatten)]
    pub entry: TraceEntry,
}

/// What a line of the trace record is.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TraceEntry {
    /// A text or a tool a request was sent, once, by its version (32 hex
    /// digits): the turns refer to it by `key`.
    Version {
        key: String,
        body: serde_json::Value,
    },
    /// One turn: the run it was (the `run_id` its messages in the
    /// transcript carry), the versions it refers to, and what it did.
    Turn {
        run: String,
        refs: Vec<String>,
        body: serde_json::Value,
    },
    /// What happened after the turn `run` ended and before the next began.
    After {
        run: String,
        body: serde_json::Value,
    },
}

impl TraceLine {
    /// A line of this build's version.
    #[must_use]
    pub const fn new(entry: TraceEntry) -> Self {
        Self {
            v: TRACE_VERSION,
            entry,
        }
    }
}

/// A session's trace record as it was read: the lines that parsed, in the
/// order they were written, and how many did not (cut short, garbage, of
/// another version).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TraceFile {
    pub lines: Vec<TraceLine>,
    pub skipped: usize,
}

/// Why a [`SessionMemory`] operation failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemoryError {
    /// No transcript is saved under this id.
    NotFound(String),
    /// The id cannot name a session (it could escape the store).
    InvalidId(String),
    /// The backend failed (I/O, decoding).
    Backend(String),
    /// Another process holds the session's writer lock: one agent writes a
    /// session at a time (`docs/design/sessions.md`, "One agent writes a
    /// session"). A frontend says it in `agent::present::session_open_elsewhere`'s
    /// words.
    Busy(String),
}

impl fmt::Display for MemoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(id) => write!(f, "session not found: {id}"),
            Self::InvalidId(id) => write!(f, "invalid session id: {id}"),
            Self::Backend(message) => f.write_str(message),
            Self::Busy(id) => write!(f, "session {id} is in use by another lulu agent"),
        }
    }
}

impl std::error::Error for MemoryError {}

/// Where one session's workspace-local state lives. Every path is relative to
/// a workspace root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionLayout {
    pub session_id: String,
    /// The session's directory; deleting the session removes it whole.
    pub root: PathBuf,
    /// Spilled tool results (`<call>.txt`).
    pub tool_cache: PathBuf,
    /// Spilled final answers (`answer-<hash>.md`).
    pub artifacts: PathBuf,
    /// JSONL index of every spill.
    pub manifest: PathBuf,
    /// JSONL execution journal.
    pub journal: PathBuf,
    /// The folder holding the io capability's record of the files this
    /// session's tools wrote (an index and the content of each file as the
    /// session first saw it), saved so `/resume` keeps the working set.
    pub changes: PathBuf,
    /// Images a tool returned as pictures, written as `<tool>-<n>.<ext>` so
    /// `describe_image` can read them (an MCP server's `image` block).
    pub images: PathBuf,
}

impl SessionLayout {
    /// The conventional layout: `<sessions_root>/<id>/{tool-cache, artifacts,
    /// manifest.jsonl, events.jsonl, changes, images}`. `None` when the id is
    /// not a single safe path component or `sessions_root` is not a plain
    /// relative path.
    #[must_use]
    pub fn under(sessions_root: &Path, session_id: &str) -> Option<Self> {
        let plain = !sessions_root.as_os_str().is_empty()
            && sessions_root
                .components()
                .all(|component| matches!(component, Component::Normal(_)));
        if !plain || !is_safe_session_id(session_id) {
            return None;
        }
        let root = sessions_root.join(session_id);
        Some(Self {
            session_id: session_id.to_string(),
            tool_cache: root.join("tool-cache"),
            artifacts: root.join("artifacts"),
            manifest: root.join("manifest.jsonl"),
            journal: root.join("events.jsonl"),
            changes: root.join("changes"),
            images: root.join("images"),
            root,
        })
    }

    /// Whether `path` has the exact shape the spill writer produces for THIS
    /// session: `<tool_cache>/<safe>.txt` or `<artifacts>/<safe>.md`, where
    /// `<safe>` is ASCII alphanumerics, `-`, `_` and `.` only. The manifest is
    /// workspace-controlled input, so nothing else may be opened from it.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn is_spill_path(&self, path: &str) -> bool {
        if path.is_empty() || path.chars().any(char::is_control) {
            return false;
        }
        let path = Path::new(path);
        if !path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
        {
            return false;
        }
        let (Some(parent), Some(file)) = (path.parent(), path.file_name().and_then(|f| f.to_str()))
        else {
            return false;
        };
        if !file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            return false;
        }
        let extension = Path::new(file).extension();
        (parent == self.tool_cache && extension.is_some_and(|ext| ext.eq_ignore_ascii_case("txt")))
            || (parent == self.artifacts
                && extension.is_some_and(|ext| ext.eq_ignore_ascii_case("md")))
    }

    /// Whether `path` lies under the directory holding every session's state
    /// (the parent of [`Self::root`]): a recoverable artifact of some session.
    #[must_use]
    pub fn is_session_state_path(&self, path: &str) -> bool {
        let sessions = self.root.parent().unwrap_or(&self.root);
        Path::new(path).starts_with(sessions)
    }
}

/// Session identity, the transcript store, and the on-disk session layout.
///
/// Implementations must be cheap to call from async code and must never block
/// the reactor on file I/O.
#[async_trait]
pub trait SessionMemory: Send + Sync + 'static {
    /// Mint a fresh id for a conversation in `cwd` and hold its writer lock
    /// ([`Self::hold_session`]), taken while nothing is saved under the id, so
    /// no other creator can save under the same id.
    async fn reserve_session_id(&self, cwd: &Path) -> Result<String, MemoryError>;

    /// Save the durable transcript for `session_id`: what is saved under it
    /// from then on is `messages`. A save of a session this memory does not
    /// hold takes its writer lock first ([`MemoryError::Busy`] when another
    /// process holds it).
    async fn save_transcript(
        &self,
        session_id: &str,
        messages: &[Message],
        model: &str,
        cwd: &str,
    ) -> Result<(), MemoryError>;

    /// Saved sessions, most recently saved first, at most `limit`.
    async fn list_sessions(&self, limit: usize) -> Vec<SessionMeta>;

    /// What is saved about `session_id` (its folder, its model), or `None`
    /// when nothing is. The default looks it up in [`Self::list_sessions`].
    async fn session_meta(&self, session_id: &str) -> Option<SessionMeta> {
        self.list_sessions(usize::MAX)
            .await
            .into_iter()
            .find(|meta| meta.id == session_id)
    }

    /// Name the saved session `session_id`: [`tidy_title`] of `title` is what
    /// [`SessionMeta::title`] says from then on, across saves and reloads.
    /// Words with nothing in them take the name back, so the session is called
    /// what its first message says again. Naming leaves the session's place
    /// in the list (when it was last saved) as it was.
    /// [`MemoryError::NotFound`] when no transcript is saved under the id.
    async fn set_title(&self, session_id: &str, title: &str) -> Result<(), MemoryError>;

    /// Put the saved session `session_id` away (`archived`) or take it back:
    /// [`SessionMeta::archived`] says so from then on, across saves and
    /// reloads. The session keeps its conversation and its place in the list
    /// (when it was last saved); archiving it twice is no error.
    /// [`MemoryError::NotFound`] when no transcript is saved under the id.
    async fn set_archived(&self, session_id: &str, archived: bool) -> Result<(), MemoryError>;

    /// Pin the saved session `session_id` (`pinned`) or take the pin off:
    /// [`SessionMeta::pinned`] says so from then on, across saves and reloads.
    /// A new pin goes after every pin there is; pinning a pinned session
    /// leaves it where it is. A pinned session is never archived: archiving
    /// takes its pin off ([`Self::set_archived`]) and pinning an archived one
    /// takes it out of the archive. Pinning moves nothing in the list (when
    /// it was last saved). [`MemoryError::NotFound`] when no transcript is
    /// saved under the id.
    async fn set_pinned(&self, session_id: &str, pinned: bool) -> Result<(), MemoryError>;

    /// The pinned sessions of every workspace, in the order they were pinned
    /// (a tie by id), however long ago each was last saved. The default reads
    /// the whole list; a backend that keeps the pins apart overrides it.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    async fn pinned_sessions(&self) -> Vec<SessionMeta> {
        let mut pinned: Vec<SessionMeta> = self
            .list_sessions(usize::MAX)
            .await
            .into_iter()
            .filter(|meta| meta.pinned.is_some())
            .collect();
        pinned.sort_by(|a, b| (a.pinned, &a.id).cmp(&(b.pinned, &b.id)));
        pinned
    }

    /// The durable transcript saved under `session_id`.
    async fn load_transcript(&self, session_id: &str) -> Result<Vec<Message>, MemoryError>;

    /// The newest [`SEARCH_SCOPE`] sessions, of every workspace, whose
    /// transcripts hold `query` (any case) in what was said, newest first,
    /// at most `limit`, each with the words around the match. A backend
    /// with an index of its own overrides it; this reads the transcripts,
    /// so what was just saved is found.
    async fn search_transcripts(&self, query: &str, limit: usize) -> Vec<TranscriptHit> {
        let mut hits = Vec::new();
        if query.trim().is_empty() {
            return hits;
        }
        for meta in self.list_sessions(SEARCH_SCOPE).await {
            if hits.len() >= limit {
                break;
            }
            let Ok(messages) = self.load_transcript(&meta.id).await else {
                continue;
            };
            if let Some(quote) = quote_around(&spoken_text(&messages), query) {
                hits.push(TranscriptHit {
                    meta,
                    quote: quote.text,
                    matched: quote.matched,
                });
            }
        }
        hits
    }

    /// Remove every trace of a session: its transcript and its workspace-local
    /// directory, and let go of its writer lock. `Ok(false)` when no
    /// transcript was saved under the id; [`MemoryError::Busy`] when another
    /// process holds the session (a delete waits a moment for a save in flight
    /// to settle first).
    async fn delete_session(&self, session_id: &str) -> Result<bool, MemoryError>;

    /// Take the writer lock of `session_id` for this memory's agent
    /// (`docs/design/sessions.md`, "One agent writes a session"): `Ok(true)`
    /// when it was taken now, `Ok(false)` when this memory held it already,
    /// [`MemoryError::Busy`] when another process holds it. An agent holds
    /// one session's lock, the one it took last: taking it lets go of every
    /// other this memory holds (a refused take lets go of nothing). The
    /// default, for a backend with no locks, holds nothing and refuses
    /// nothing.
    async fn hold_session(&self, session_id: &str) -> Result<bool, MemoryError> {
        let _ = session_id;
        Ok(false)
    }

    /// Let go of the writer lock of `session_id`, when held.
    fn let_go_session(&self, session_id: &str) {
        let _ = session_id;
    }

    /// Let go of the writer lock of every session this memory holds but
    /// `keep`: the agent moved to another session, or (`None`) to none.
    fn let_go_sessions(&self, keep: Option<&str>) {
        let _ = keep;
    }

    /// Add `lines` to the trace record of the saved session `session_id`,
    /// in one write, every string in them redacted on the way to disk. The
    /// record is bounded: past its bound the oldest turns go, with the
    /// versions only they referred to, and so do turns the transcript no
    /// longer holds. [`MemoryError::NotFound`] when no transcript is saved
    /// under the id. The default keeps nothing: a backend with no record
    /// shows a saved turn as your message and the answer.
    async fn append_trace(
        &self,
        session_id: &str,
        lines: Vec<TraceLine>,
    ) -> Result<(), MemoryError> {
        let _ = (session_id, lines);
        Ok(())
    }

    /// The trace record of `session_id`: every line that reads, in order.
    /// A record missing, cut short or partly garbage never fails: what does
    /// not read is counted in [`TraceFile::skipped`].
    async fn load_trace(&self, session_id: &str) -> TraceFile {
        let _ = session_id;
        TraceFile::default()
    }

    /// Where `session_id`'s workspace-local state lives, or `None` for an id
    /// this backend cannot lay out.
    fn layout(&self, session_id: &str) -> Option<SessionLayout>;

    /// The folder, relative to the workspace root, under which every session
    /// keeps its workspace-local state (`.lulu/sessions` for the file
    /// backend); `None` for a backend with no such folder. The system prompt
    /// names it from here, so it is never written down anywhere else.
    fn sessions_dir(&self) -> Option<PathBuf> {
        None
    }
}

#[cfg(test)]
mod tests;
