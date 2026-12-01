use capabilities_core::{tidy_title, SessionMeta};
use chrono::Utc;
use model::{normalize_messages_default, Message};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(test)]
use std::time::SystemTime;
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
    #[error("session claim does not match this store and id")]
    ClaimMismatch,
}

/// Current session-file schema version. Bump when the persisted shape of
/// [`model::Message`] (or this envelope) changes incompatibly, and handle the
/// older number in [`SessionStore::load`]. Files written before versioning existed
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
/// reference. Saving used to build a throwaway `Vec<serde_json::Value>`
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

/// Light projection of a session file for [`SessionStore::list`]. Deserializing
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
/// without the context lulu appends to a prompt, cut to fit a list row. What
/// a session was named ([`SessionStore::set_title`]) wins over it.
fn session_title(messages: &[RoleTag]) -> Option<String> {
    const MAX_CHARS: usize = capabilities_core::TITLE_MAX_CHARS;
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

/// Transcript files rooted at one directory: `<dir>/<id>.json`, owner-only.
///
/// This is the file backend of the memory capability, which owns session
/// identity and the workspace-local layout. The store knows nothing about
/// workspaces: it keeps transcripts, the exclusive-create claims that protect
/// a fresh id, and a size bound on how many transcripts it keeps.
#[derive(Clone, Debug)]
pub struct SessionStore {
    dir: PathBuf,
}

/// Exclusive create-new claim on one id, held until its first transcript is
/// published. A sidecar `.<id>.reserve` file carries the claim across
/// processes; dropping the claim removes it.
#[derive(Debug)]
pub struct SessionClaim {
    id: String,
    dir: PathBuf,
    file: Arc<ReservationFile>,
}

impl SessionClaim {
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }
}

/// A transcript removed from the store. `cwd` is the workspace root recorded
/// in it, present only when the file named the id it was stored under, so a
/// caller never cleans up another session's workspace state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovedTranscript {
    pub id: String,
    pub cwd: Option<String>,
}

impl SessionStore {
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The directory holding the transcripts.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Claim `session_id` for a first save. `None` when another creator holds
    /// the claim or a transcript is already saved under it.
    pub async fn claim_id(&self, session_id: &str) -> Result<Option<SessionClaim>, SessionError> {
        prepare_session_dir(&self.dir).await?;
        Ok(reserve_session_id(&self.dir, session_id)
            .await?
            .map(|file| SessionClaim {
                id: session_id.to_string(),
                dir: self.dir.clone(),
                file,
            }))
    }

    /// Save `messages` as the transcript of `session_id`, replacing an earlier
    /// save. Pass the id's claim for its first save; the claim stays valid
    /// until the caller drops it.
    #[tracing::instrument(
        skip(self, messages, claim),
        fields(
            session.model = %model_name,
            session.message_count = messages.len(),
        ),
    )]
    pub async fn save(
        &self,
        messages: &[Message],
        model_name: &str,
        cwd: &str,
        session_id: &str,
        claim: Option<&SessionClaim>,
    ) -> Result<(), SessionError> {
        if let Some(claim) = claim {
            if claim.dir != self.dir || claim.id != session_id {
                return Err(SessionError::ClaimMismatch);
            }
        }
        prepare_session_dir(&self.dir).await?;
        write_session_in(
            &self.dir,
            messages,
            model_name,
            cwd,
            session_id,
            claim.map(|claim| claim.file.clone()),
        )
        .await
    }

    /// Saved transcripts, most recently saved first, at most `limit`.
    pub async fn list(&self, limit: usize) -> Vec<SessionMeta> {
        list_sessions_in(&self.dir, limit).await
    }

    /// Name the session `session_id` (see
    /// [`capabilities_core::SessionMemory::set_title`]). The name is a file of
    /// its own beside the transcript, so naming a session neither rewrites its
    /// history nor moves it in the list, and a save never loses it; deleting
    /// or pruning the session removes it.
    pub async fn set_title(&self, session_id: &str, title: &str) -> Result<(), SessionError> {
        let path = self.beside_saved(session_id, title_file_path_in)?;
        self.write_beside(session_id, &path, tidy_title(title))
            .await
    }

    /// Put the session `session_id` away or take it back (see
    /// [`capabilities_core::SessionMemory::set_archived`]). The mark is a file
    /// of its own beside the transcript, as the name is, so archiving neither
    /// rewrites the history nor moves the session in the list, and a save
    /// never loses it; deleting or pruning the session removes it.
    pub async fn set_archived(&self, session_id: &str, archived: bool) -> Result<(), SessionError> {
        let path = self.beside_saved(session_id, archive_file_path_in)?;
        self.write_beside(session_id, &path, archived.then(String::new))
            .await?;
        if archived {
            // A session put away is not pinned.
            let pin = pin_file_path_in(&self.dir, session_id)?;
            self.write_beside(session_id, &pin, None).await?;
        }
        Ok(())
    }

    /// Pin the session `session_id` or take its pin off (see
    /// [`capabilities_core::SessionMemory::set_pinned`]). The pin is a file of
    /// its own beside the transcript, `<id>.pinned`, holding its place in the
    /// pinned order: one more than the latest pin there is. Pinning a pinned
    /// session leaves the file as it is, so the pin keeps its place; pinning
    /// an archived one takes the archive mark off. Deleting or pruning the
    /// session removes it.
    pub async fn set_pinned(&self, session_id: &str, pinned: bool) -> Result<(), SessionError> {
        let path = self.beside_saved(session_id, pin_file_path_in)?;
        if !pinned {
            return self.write_beside(session_id, &path, None).await;
        }
        if read_pin(&path).await.is_none() {
            let next = pins_in(&self.dir)
                .await
                .into_iter()
                .map(|(_, at)| at)
                .max()
                .map_or(1, |latest| latest.saturating_add(1));
            self.write_beside(session_id, &path, Some(next.to_string()))
                .await?;
        }
        let mark = archive_file_path_in(&self.dir, session_id)?;
        self.write_beside(session_id, &mark, None).await
    }

    /// The pinned sessions, in pin order (a tie by id), however old: the
    /// pins are read apart from the transcripts, so a pin is found past any
    /// listing's limit.
    pub async fn pinned(&self) -> Vec<SessionMeta> {
        let mut out = Vec::new();
        for (id, _) in pins_in(&self.dir).await {
            let Ok(path) = session_file_path_in(&self.dir, &id) else {
                continue;
            };
            if let Some(meta) = read_session_meta(&path).await {
                if meta.pinned.is_some() {
                    out.push(meta);
                }
            }
        }
        out.sort_by(|a, b| (a.pinned, &a.id).cmp(&(b.pinned, &b.id)));
        out
    }

    /// The path of a file kept beside the saved transcript of `session_id`.
    fn beside_saved(
        &self,
        session_id: &str,
        path_in: fn(&Path, &str) -> Result<PathBuf, SessionError>,
    ) -> Result<PathBuf, SessionError> {
        if !self.contains(session_id) {
            return Err(SessionError::NotFound(session_id.to_string()));
        }
        path_in(&self.dir, session_id)
    }

    /// Write `content` to `path`, or with `None` remove it. A delete or a
    /// prune between the check and the write took the session: what was
    /// written must not outlive it.
    async fn write_beside(
        &self,
        session_id: &str,
        path: &Path,
        content: Option<String>,
    ) -> Result<(), SessionError> {
        match content {
            Some(content) => {
                write_atomic(path.to_path_buf(), content, None).await?;
                if !self.contains(session_id) {
                    let _ = tokio::fs::remove_file(path).await;
                    return Err(SessionError::NotFound(session_id.to_string()));
                }
            }
            None => match tokio::fs::remove_file(path).await {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            },
        }
        Ok(())
    }

    /// What the transcript saved under `session_id` says about it, reading
    /// that one file. `None` when none is saved or it cannot be read.
    pub async fn meta(&self, session_id: &str) -> Option<SessionMeta> {
        let path = session_file_path_in(&self.dir, session_id).ok()?;
        read_session_meta(&path).await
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

    /// Remove the transcript of `session_id`. `None` when there was none.
    pub async fn delete(
        &self,
        session_id: &str,
    ) -> Result<Option<RemovedTranscript>, SessionError> {
        let path = session_file_path_in(&self.dir, session_id)?;
        if path.exists() {
            Ok(Some(delete_session_record(&path, session_id).await?))
        } else {
            Ok(None)
        }
    }

    /// Whether a transcript is saved under `session_id`. Synchronous so a
    /// blocking sweep can ask it.
    #[must_use]
    pub fn contains(&self, session_id: &str) -> bool {
        session_file_path_in(&self.dir, session_id).is_ok_and(|path| path.exists())
    }

    /// Keep only the newest transcripts, removing the rest. Returns what was
    /// removed so the caller can remove the matching workspace state.
    /// Best-effort: failures are skipped, never reported.
    pub async fn prune(&self) -> Vec<RemovedTranscript> {
        prune_sessions(&self.dir).await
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
mod trace;

use retention::{delete_session_record, prune_sessions, scan_sessions_by_mtime};
use trace::{is_trace_leftover, trace_file_path_in, trace_lock_path_in};
pub use trace::{TRACE_MAX_BYTES, TRACE_MAX_TURNS};

/// Build the on-disk path for a session id, rejecting anything that could
/// escape the sessions directory. Minted ids are alnum/`-`/`_` only, but
/// `load`/`delete`/resume can be handed an id from the CLI or another session file, so a `..` or
/// `/` in the id must never be joined into a path verbatim.
fn session_file_path_in(dir: &Path, session_id: &str) -> Result<PathBuf, SessionError> {
    if !is_valid_session_id(session_id) {
        return Err(SessionError::InvalidId(session_id.to_string()));
    }
    Ok(dir.join(format!("{session_id}.json")))
}

/// The file holding the name given to a session, `<id>.title` beside its
/// transcript.
pub(super) fn title_file_path_in(dir: &Path, session_id: &str) -> Result<PathBuf, SessionError> {
    if !is_valid_session_id(session_id) {
        return Err(SessionError::InvalidId(session_id.to_string()));
    }
    Ok(dir.join(format!("{session_id}.title")))
}

/// The file marking a session as archived, `<id>.archived` beside its
/// transcript.
pub(super) fn archive_file_path_in(dir: &Path, session_id: &str) -> Result<PathBuf, SessionError> {
    if !is_valid_session_id(session_id) {
        return Err(SessionError::InvalidId(session_id.to_string()));
    }
    Ok(dir.join(format!("{session_id}.archived")))
}

/// The file pinning a session, `<id>.pinned` beside its transcript, holding
/// its place in the pinned order.
pub(super) fn pin_file_path_in(dir: &Path, session_id: &str) -> Result<PathBuf, SessionError> {
    if !is_valid_session_id(session_id) {
        return Err(SessionError::InvalidId(session_id.to_string()));
    }
    Ok(dir.join(format!("{session_id}.pinned")))
}

/// The place a pin file holds, or `None` when there is none or it does not
/// say a number.
async fn read_pin(path: &Path) -> Option<u64> {
    tokio::fs::read_to_string(path)
        .await
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// Every pin under `dir` that names a session id, with its place; a pin with
/// no transcript beside it is still here (the next prune takes it).
async fn pins_in(dir: &Path) -> Vec<(String, u64)> {
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return Vec::new();
    };
    let mut pins = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|name| name.strip_suffix(".pinned")) else {
            continue;
        };
        if !is_valid_session_id(id) {
            continue;
        }
        if let Some(at) = read_pin(&entry.path()).await {
            pins.push((id.to_string(), at));
        }
    }
    pins
}

#[cfg(test)]
fn session_file_path(session_id: &str) -> Result<PathBuf, SessionError> {
    session_file_path_in(Path::new("sessions"), session_id)
}

fn is_valid_session_id(session_id: &str) -> bool {
    !session_id.is_empty()
        && session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The sidecar behind a [`SessionClaim`].
///
/// UUID collisions are already vanishingly unlikely, but persistence must not
/// rely on probability to avoid overwriting an unrelated transcript. Every
/// creator of a fresh id claims this sidecar before publishing the JSON file.
/// A competing creator either sees the sidecar or the already-published JSON
/// and mints another id. Saves of a known session skip it: those are updates
/// and must replace the prior transcript.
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
) -> Result<(), SessionError> {
    let now = Utc::now();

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
    Ok(())
}

async fn list_sessions_in(dir: &Path, limit: usize) -> Vec<SessionMeta> {
    let mut files = scan_sessions_by_mtime(dir).await;
    files.truncate(limit);

    let mut out = Vec::new();
    for (path, _) in files {
        if let Some(meta) = read_session_meta(&path).await {
            out.push(meta);
        }
    }
    out
}

/// What one saved transcript says about its session, or `None` when it
/// cannot be read or parsed.
async fn read_session_meta(path: &Path) -> Option<SessionMeta> {
    let content = tokio::fs::read_to_string(path).await.ok()?;
    let file = serde_json::from_str::<SessionHeader>(&content).ok()?;
    let turns = file.messages.iter().filter(|m| m.role == "user").count();
    let beside = path
        .parent()
        .zip(path.file_stem().and_then(|stem| stem.to_str()));
    let archived = match beside.and_then(|(dir, stem)| archive_file_path_in(dir, stem).ok()) {
        Some(mark) => tokio::fs::try_exists(mark).await.unwrap_or(false),
        None => false,
    };
    let pinned = match beside.and_then(|(dir, stem)| pin_file_path_in(dir, stem).ok()) {
        Some(pin) if !archived => read_pin(&pin).await,
        _ => None,
    };
    let given = match beside.and_then(|(dir, stem)| title_file_path_in(dir, stem).ok()) {
        Some(named) => tokio::fs::read_to_string(named).await.ok(),
        None => None,
    };
    let title = given
        .as_deref()
        .and_then(tidy_title)
        .or_else(|| session_title(&file.messages));
    Some(SessionMeta {
        id: file.id,
        timestamp: file.timestamp,
        model: file.model,
        cwd: file.cwd,
        turns,
        title,
        archived,
        pinned,
    })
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

#[cfg(test)]
mod tests;
