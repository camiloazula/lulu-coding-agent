use chrono::Utc;
use model::{normalize_messages_default, Message};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(test)]
use std::time::SystemTime;
use thiserror::Error;
use uuid::Uuid;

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
    #[error("session id reservation belongs to a different transcript store")]
    ReservationStoreMismatch,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMeta {
    pub id: String,
    pub timestamp: String,
    pub model: String,
    pub cwd: String,
    pub turns: usize,
    /// The first line of the first user message, for a session list.
    pub title: Option<String>,
}

/// Current session-file schema version. Bump when the persisted shape of
/// [`model::Message`] (or this envelope) changes incompatibly, and handle the
/// older number in [`load_session`]. Files written before versioning existed
/// deserialize as `0` via the `default`.
const SESSION_FILE_VERSION: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
struct SessionFile {
    #[serde(default)]
    version: u32,
    id: String,
    timestamp: String,
    model: String,
    cwd: String,
    messages: Vec<serde_json::Value>,
}

/// Write-side projection of a session that serializes the message slice by
/// reference. `save_session` used to build a throwaway `Vec<serde_json::Value>`
/// DOM of the whole history every turn (`to_value` per message, then
/// re-serialize the tree) purely to fit [`SessionFile`]'s read-side field type;
/// serializing `&[Message]` directly produces byte-identical output with no
/// intermediate DOM. `SessionFile` stays `Vec<Value>` for the *read* path.
#[derive(Serialize)]
struct SessionFileRef<'a> {
    version: u32,
    id: &'a str,
    timestamp: &'a str,
    model: &'a str,
    cwd: &'a str,
    messages: &'a [Message],
}

/// Light projection of a session file for `list_sessions`. Deserializing
/// each message as just its `role` (serde skips the rest of every message
/// object) avoids building the full `Vec<serde_json::Value>` — and the
/// nested part/tool-call trees inside it — only to count user turns and
/// throw the bodies away.
#[derive(Deserialize)]
struct SessionHeader {
    id: String,
    timestamp: String,
    model: String,
    cwd: String,
    #[serde(default)]
    messages: Vec<RoleTag>,
}

#[derive(Deserialize)]
struct RoleTag {
    #[serde(default)]
    role: String,
    #[serde(default)]
    parts: Vec<PartHead>,
}

/// The one field of a part a listing needs: the text of a text part.
#[derive(Deserialize)]
struct PartHead {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    content: Option<String>,
}

/// What a session is about, from its first user message: the first line,
/// without the context lulu appends to a prompt, cut to fit a list row.
fn session_title(messages: &[RoleTag]) -> Option<String> {
    const MAX_CHARS: usize = 80;
    let text = messages
        .iter()
        .find(|m| m.role == "user")?
        .parts
        .iter()
        .find(|p| p.kind == "text")?
        .content
        .as_deref()?;
    let text = text
        .split("\n\nContext for this request:")
        .next()
        .unwrap_or(text);
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    let mut title: String = line.chars().take(MAX_CHARS).collect();
    if line.chars().count() > MAX_CHARS {
        title.push('…');
    }
    Some(title)
}

#[derive(Deserialize)]
struct SessionLocation {
    id: String,
    cwd: String,
}

fn sessions_dir() -> PathBuf {
    std::env::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".lulu")
        .join("sessions")
}

/// Session transcript storage rooted at an explicit directory.
///
/// Production callers normally use the module-level helpers, which target the
/// user's `~/.lulu/sessions` directory. An explicit store keeps embedders and
/// tests isolated from that process-global location.
#[derive(Clone, Debug)]
pub struct SessionStore {
    dir: PathBuf,
}

/// Exclusive create-new claim for a session id minted before its first save.
///
/// The engine needs a stable id while a turn is running so tracing, history,
/// and spill artifacts all use the same identity as the eventual transcript.
/// Holding this non-cloneable token prevents another automatic creator from
/// claiming that id until the first save succeeds or the engine abandons it.
#[derive(Debug)]
pub struct SessionIdReservation {
    id: String,
    dir: PathBuf,
    claim: Arc<ReservationFile>,
}

impl SessionIdReservation {
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }
}

impl SessionStore {
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub async fn save_session(
        &self,
        messages: &[Message],
        model_name: &str,
        cwd: &str,
        session_id: Option<&str>,
    ) -> Result<String, SessionError> {
        save_session_in(&self.dir, messages, model_name, cwd, session_id).await
    }

    /// Mint and exclusively claim a new id without publishing an empty
    /// transcript. The returned token must be supplied to
    /// [`SessionStore::save_reserved_session`] for the first durable save.
    pub async fn reserve_session_id(
        &self,
        cwd: &Path,
    ) -> Result<SessionIdReservation, SessionError> {
        prepare_session_dir(&self.dir).await?;
        let (id, claim) = mint_reserved_session_id(&self.dir, cwd).await?;
        Ok(SessionIdReservation {
            id,
            dir: self.dir.clone(),
            claim,
        })
    }

    /// Publish the first transcript for an id claimed by this store.
    pub async fn save_reserved_session(
        &self,
        messages: &[Message],
        model_name: &str,
        cwd: &str,
        reservation: &SessionIdReservation,
    ) -> Result<String, SessionError> {
        if reservation.dir != self.dir {
            return Err(SessionError::ReservationStoreMismatch);
        }
        prepare_session_dir(&self.dir).await?;
        write_session_in(
            &self.dir,
            messages,
            model_name,
            cwd,
            reservation.id(),
            Some(reservation.claim.clone()),
        )
        .await
    }

    pub async fn list_sessions(&self, limit: usize) -> Vec<SessionMeta> {
        list_sessions_in(&self.dir, limit).await
    }

    pub async fn load_session(&self, session_id: &str) -> Result<Vec<Message>, SessionError> {
        load_session_in(&self.dir, session_id).await
    }

    pub async fn delete_session(&self, session_id: &str) -> Result<bool, SessionError> {
        delete_session_in(&self.dir, session_id).await
    }
}

impl Default for SessionStore {
    fn default() -> Self {
        Self::new(sessions_dir())
    }
}

// Atomic-write discipline for session JSON, kept local to this store. The
// directory is owner-only (0700) and the files owner-rw (0600); without the
// explicit chmod they would inherit the process umask and typically be
// world-readable (0755/0644). Session JSON holds the full transcript.

/// Best-effort tighten of Unix permissions; a no-op on other platforms and
/// silently ignored on error (a failed `chmod` must never fail a write).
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

async fn write_atomic(
    final_path: PathBuf,
    content: String,
    reservation: Option<Arc<ReservationFile>>,
) -> std::io::Result<()> {
    tokio::task::spawn_blocking(move || {
        let result = secure_storage::write_private_atomic(&final_path, content.as_bytes());
        // A cancelled async waiter detaches a running blocking task. Retain a
        // private claim clone in that task until publication actually settles,
        // so another creator cannot enter between waiter cancellation and the
        // eventual atomic rename.
        drop(reservation);
        result
    })
    .await
    .map_err(std::io::Error::other)?
}

mod retention;

pub use retention::sweep_workspace_orphans_background;
use retention::{delete_session_record, prune_sessions, scan_sessions_by_mtime};

/// Build the on-disk path for a session id, rejecting anything that could
/// escape the sessions directory. Internally generated ids are
/// `<timestamp>-<slug>-<uuid>` (alnum/`-`/`_` only), but `load`/`delete`/resume
/// can be handed an id from the CLI or another session file, so a `..` or
/// `/` in the id must never be joined into a path verbatim.
fn session_file_path_in(dir: &Path, session_id: &str) -> Result<PathBuf, SessionError> {
    if !is_valid_session_id(session_id) {
        return Err(SessionError::InvalidId(session_id.to_string()));
    }
    Ok(dir.join(format!("{session_id}.json")))
}

#[cfg(test)]
fn session_file_path(session_id: &str) -> Result<PathBuf, SessionError> {
    session_file_path_in(&sessions_dir(), session_id)
}

fn is_valid_session_id(session_id: &str) -> bool {
    !session_id.is_empty()
        && session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn slugify(text: &str, max_len: usize) -> String {
    let slug: String = text
        .chars()
        .map(|c| {
            // ASCII-only, matching `is_valid_session_id`: a session id built
            // from this slug must pass that gate, so a non-ASCII directory name
            // (e.g. `café`) has to collapse to `-` rather than keep a codepoint
            // the id validator would later reject.
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug.trim_matches('-').to_string();
    // Collapse multiple dashes
    let mut result = String::new();
    let mut prev_dash = false;
    for c in slug.chars() {
        if c == '-' {
            if !prev_dash {
                result.push(c);
            }
            prev_dash = true;
        } else {
            result.push(c);
            prev_dash = false;
        }
    }
    if result.is_empty() {
        "session".into()
    } else {
        result.chars().take(max_len).collect()
    }
}

/// Mint a fresh `<timestamp>-<slug>-<uuid>` session id from `cwd`'s directory
/// name. The readable prefix makes files recognizable to people while the UUID
/// keeps sessions created in the same project and second distinct, including
/// across processes. This is the single owner of the id shape: a caller that
/// needs a stable id up front (e.g. the engine, to key a turn's tracing span
/// and its spill artifacts before the first save) gets one that `save_session`
/// accepts verbatim.
#[must_use]
pub fn mint_session_id(cwd: &Path) -> String {
    let ts = Utc::now().format("%Y%m%d-%H%M%S");
    let name = cwd.file_name().map_or_else(
        || "session".to_string(),
        |n| n.to_string_lossy().to_string(),
    );
    format!("{ts}-{}-{}", slugify(&name, 24), Uuid::new_v4().simple())
}

/// Exclusive create-new claim for one automatically minted id.
///
/// UUID collisions are already vanishingly unlikely, but persistence must not
/// rely on probability to avoid overwriting an unrelated transcript. All
/// automatic creators claim this sidecar before publishing the JSON file. A
/// competing creator either sees the sidecar or the already-published JSON and
/// mints another id. Explicit `session_id` saves intentionally skip this path:
/// those are updates to a known session and must replace its prior transcript.
#[derive(Debug)]
struct ReservationFile {
    path: PathBuf,
}

impl Drop for ReservationFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

async fn reserve_session_id(
    dir: &Path,
    session_id: &str,
) -> Result<Option<Arc<ReservationFile>>, SessionError> {
    let final_path = session_file_path_in(dir, session_id)?;
    let reservation_path_for_open = dir.join(format!(".{session_id}.reserve"));
    let opened = tokio::task::spawn_blocking(move || {
        #[cfg(unix)]
        let result = {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&reservation_path_for_open)
        };
        #[cfg(not(unix))]
        let result = {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&reservation_path_for_open)
        };
        result.map(|file| {
            drop(file);
            Arc::new(ReservationFile {
                path: reservation_path_for_open,
            })
        })
    })
    .await
    .map_err(std::io::Error::other)?;

    match opened {
        Ok(reservation) => {
            if tokio::fs::try_exists(final_path).await? {
                Ok(None)
            } else {
                Ok(Some(reservation))
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(None),
        Err(error) => Err(error.into()),
    }
}

async fn mint_reserved_session_id(
    dir: &Path,
    cwd: &Path,
) -> Result<(String, Arc<ReservationFile>), SessionError> {
    loop {
        let session_id = mint_session_id(cwd);
        if let Some(reservation) = reserve_session_id(dir, &session_id).await? {
            return Ok((session_id, reservation));
        }
    }
}

#[tracing::instrument(
    skip(messages),
    fields(
        session.id = tracing::field::Empty,
        session.model = %model_name,
        session.message_count = messages.len(),
    ),
)]
pub async fn save_session(
    messages: &[Message],
    model_name: &str,
    cwd: &str,
    session_id: Option<&str>,
) -> Result<String, SessionError> {
    SessionStore::default()
        .save_session(messages, model_name, cwd, session_id)
        .await
}

async fn save_session_in(
    dir: &Path,
    messages: &[Message],
    model_name: &str,
    cwd: &str,
    session_id: Option<&str>,
) -> Result<String, SessionError> {
    prepare_session_dir(dir).await?;
    let (sid, reservation) = if let Some(session_id) = session_id {
        (session_id.to_string(), None)
    } else {
        let (session_id, reservation) = mint_reserved_session_id(dir, Path::new(cwd)).await?;
        (session_id, Some(reservation))
    };
    write_session_in(dir, messages, model_name, cwd, &sid, reservation).await
}

async fn prepare_session_dir(dir: &Path) -> Result<(), SessionError> {
    tokio::fs::create_dir_all(dir).await?;
    // Lock the dir down on every save/reservation so a dir created by an older
    // build (default 0755) is retroactively tightened, not just freshly made.
    set_mode(dir, 0o700).await;
    Ok(())
}

async fn write_session_in(
    dir: &Path,
    messages: &[Message],
    model_name: &str,
    cwd: &str,
    sid: &str,
    reservation: Option<Arc<ReservationFile>>,
) -> Result<String, SessionError> {
    let now = Utc::now();
    tracing::Span::current().record("session.id", sid);

    // Serialize the message slice by reference — no intermediate `Vec<Value>`
    // DOM. Serializing a plain `Message` is infallible in practice; a genuine
    // failure now surfaces as a save error (via `?`) instead of silently
    // dropping one message, which is the safer failure for a transcript.
    let timestamp = now.to_rfc3339();
    let file = SessionFileRef {
        version: SESSION_FILE_VERSION,
        id: sid,
        timestamp: &timestamp,
        model: model_name,
        cwd,
        messages,
    };

    let content = serde_json::to_string(&file)?;

    // Atomic write: stage into a temp file then rename, so a crash or
    // concurrent reader never sees a half-written (corrupt) session file.
    // The shared helper also locks the file to 0600 before the rename.
    let final_path = session_file_path_in(dir, sid)?;
    write_atomic(final_path, content, reservation).await?;

    prune_sessions(dir).await;
    Ok(sid.to_string())
}

pub async fn list_sessions(limit: usize) -> Vec<SessionMeta> {
    SessionStore::default().list_sessions(limit).await
}

async fn list_sessions_in(dir: &Path, limit: usize) -> Vec<SessionMeta> {
    let mut files = scan_sessions_by_mtime(dir).await;
    files.truncate(limit);

    let mut out = Vec::new();
    for (path, _) in files {
        if let Ok(content) = tokio::fs::read_to_string(&path).await {
            if let Ok(file) = serde_json::from_str::<SessionHeader>(&content) {
                let turns = file.messages.iter().filter(|m| m.role == "user").count();
                let title = session_title(&file.messages);
                out.push(SessionMeta {
                    id: file.id,
                    timestamp: file.timestamp,
                    model: file.model,
                    cwd: file.cwd,
                    turns,
                    title,
                });
            }
        }
    }
    out
}

// `level = "debug"`: load runs at startup / on session-switch, outside any
// `session.turn` span, so at info it would surface as its own orphan root trace
// in the OTLP backend (see `Engine::with_session`). Save stays at info — it runs
// inside the turn and nests correctly.
#[tracing::instrument(
    level = "debug",
    fields(
        session.id = %session_id,
        session.message_count = tracing::field::Empty,
    ),
)]
pub async fn load_session(session_id: &str) -> Result<Vec<Message>, SessionError> {
    SessionStore::default().load_session(session_id).await
}

async fn load_session_in(dir: &Path, session_id: &str) -> Result<Vec<Message>, SessionError> {
    let path = session_file_path_in(dir, session_id)?;
    if !path.exists() {
        return Err(SessionError::NotFound(session_id.to_string()));
    }
    let content = tokio::fs::read_to_string(&path).await?;
    let file: SessionFile = serde_json::from_str(&content)?;
    let messages = decode_session_messages(session_id, file);
    tracing::Span::current().record("session.message_count", messages.len());
    Ok(messages)
}

fn decode_session_messages(session_id: &str, file: SessionFile) -> Vec<Message> {
    if file.version > SESSION_FILE_VERSION {
        tracing::warn!(
            session.id = %session_id,
            file_version = file.version,
            supported_version = SESSION_FILE_VERSION,
            "session file written by a newer build; messages it added shapes for may be dropped"
        );
    }
    let total = file.messages.len();
    let messages: Vec<Message> = file
        .messages
        .iter()
        .filter_map(|v| match serde_json::from_value(v.clone()) {
            Ok(m) => Some(m),
            Err(e) => {
                tracing::warn!(session.id = %session_id, error = %e, "skipping unreadable message in session file");
                None
            }
        })
        .collect();
    if messages.len() < total {
        tracing::warn!(
            session.id = %session_id,
            dropped = total - messages.len(),
            total,
            "session loaded with missing messages — transcript shape predates this build"
        );
    }
    normalize_messages_default(messages)
}

pub async fn delete_session(session_id: &str) -> Result<bool, SessionError> {
    SessionStore::default().delete_session(session_id).await
}

async fn delete_session_in(dir: &Path, session_id: &str) -> Result<bool, SessionError> {
    let path = session_file_path_in(dir, session_id)?;
    if path.exists() {
        delete_session_record(&path, session_id).await?;
        Ok(true)
    } else {
        Ok(false)
    }
}

#[cfg(test)]
mod tests;
