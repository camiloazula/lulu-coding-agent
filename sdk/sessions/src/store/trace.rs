//! A session's trace record: `<id>.trace` beside its log, one JSON
//! line per [`TraceLine`], appended a turn at a time and bounded.
//!
//! The store keeps the lines and their bound and never reads a turn's body:
//! it reads the envelope (the turn's run, the versions it refers to). What
//! is redacted before it is written is the memory capability's to do.
//!
//! Every write takes `<id>.trace.lock` first, so two processes on one
//! session (the terminal and the app) never lose a line between one's read
//! and the other's rewrite. A version is written once a record: one the
//! record holds already is not written again, whoever wrote it, and one a
//! trim let go is written again the next time a turn refers to it.

use std::collections::{HashMap, HashSet};
use std::fs::{File, TryLockError};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use capabilities_core::{TraceEntry, TraceFile, TraceLine, TRACE_VERSION};
use serde::Deserialize;

use super::{is_valid_session_id, log, log_path_in, SessionError, SessionStore};

/// The most bytes a session's trace record holds; past it, the oldest turns
/// go, with the versions and the lines only they need.
pub const TRACE_MAX_BYTES: u64 = 2 * 1024 * 1024;
/// The most turns a session's trace record holds before its oldest go.
pub const TRACE_MAX_TURNS: usize = 100;
/// What a record past its bound is cut back to, as a share of the bound, so
/// the next turns do not each rewrite it.
const TRIM_TO_PERCENT: u64 = 75;
/// How long a write waits for another process's write of the same record.
const LOCK_WAIT: Duration = Duration::from_secs(2);

/// The file holding a session's trace record, `<id>.trace` beside its log.
pub(super) fn trace_file_path_in(dir: &Path, session_id: &str) -> Result<PathBuf, SessionError> {
    if !is_valid_session_id(session_id) {
        return Err(SessionError::InvalidId(session_id.to_string()));
    }
    Ok(dir.join(format!("{session_id}.trace")))
}

/// The lock every write of `<id>.trace` takes, `<id>.trace.lock`.
pub(super) fn trace_lock_path_in(dir: &Path, session_id: &str) -> Result<PathBuf, SessionError> {
    Ok(trace_file_path_in(dir, session_id)?.with_extension("trace.lock"))
}

/// Whether `name` is a file a trace record's writes leave beside it: its lock,
/// or a rewrite's temporary file a crash left (`<id>.trace.<…>.tmp`).
pub(super) fn is_trace_leftover(name: &str) -> Option<&str> {
    if let Some(id) = name.strip_suffix(".trace.lock") {
        return Some(id);
    }
    let (id, rest) = name.split_once(".trace.")?;
    rest.strip_suffix(".tmp").map(|_| id)
}

/// The start of a line of this build's envelope of `kind`: the envelope is
/// written `{"v":…,"kind":…` first.
fn prefix(kind: &str) -> String {
    format!("{{\"v\":{TRACE_VERSION},\"kind\":\"{kind}\"")
}

/// The key of a version line, read from its envelope's start alone.
fn version_key(line: &str) -> Option<&str> {
    let rest = line.strip_prefix(&prefix("version"))?;
    let key = rest.strip_prefix(",\"key\":\"")?;
    key.get(..32).filter(|_| key[32..].starts_with('"'))
}

/// Every line of `content` that reads as this build's [`TraceLine`], in
/// order, and how many did not.
fn parse(content: &str) -> TraceFile {
    let mut file = TraceFile::default();
    for line in content.lines() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<TraceLine>(line) {
            Ok(parsed) if parsed.version == TRACE_VERSION => file.lines.push(parsed),
            _ => file.skipped += 1,
        }
    }
    file
}

/// The one field of a message the runs are read from.
#[derive(Deserialize)]
struct RunTag {
    #[serde(default)]
    run_id: Option<String>,
}

/// The runs the session's log at `path` holds, read from its messages alone;
/// `None` when it cannot be read or holds no `session` record, and a trim
/// then holds every run (it bounds the record by its size alone).
fn runs_in(path: &Path) -> Option<HashSet<String>> {
    let text = log::read(path)?;
    let session = path.file_stem()?.to_string_lossy().into_owned();
    let replayed = log::replay::<RunTag>(&session, &text);
    replayed.head.as_ref()?;
    Some(
        replayed
            .messages
            .into_iter()
            .filter_map(|tag| tag.run_id)
            .collect(),
    )
}

/// Take the record's lock, waiting up to [`LOCK_WAIT`] for another writer.
fn lock(path: &Path) -> std::io::Result<File> {
    let file = secure_storage::open_private_lock(path)?;
    let deadline = Instant::now() + LOCK_WAIT;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(TryLockError::WouldBlock) => {
                return Err(std::io::Error::other(
                    "the trace record is held by another writer",
                ))
            }
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }
}

/// What the record at `path` holds now, never through a link at `path`.
fn read_record(path: &Path) -> std::io::Result<String> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(std::io::Error::other(
            "the trace record is a link; it is not followed",
        )),
        Ok(_) => Ok(String::from_utf8_lossy(&std::fs::read(path)?).into_owned()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error),
    }
}

impl SessionStore {
    /// Append `lines` to the trace record of the saved session `session_id`
    /// in one write (a new line first when the file ends inside one, as a
    /// write cut short leaves it), a version the record holds already left
    /// out; past its bound the record is cut back instead, in one atomic
    /// rewrite. [`SessionError::NotFound`] when no log is saved under the
    /// id.
    pub async fn append_trace(
        &self,
        session_id: &str,
        lines: &[TraceLine],
    ) -> Result<(), SessionError> {
        let path = trace_file_path_in(self.dir(), session_id)?;
        let lock_path = trace_lock_path_in(self.dir(), session_id)?;
        let transcript = log_path_in(self.dir(), session_id)?;
        if !self.contains(session_id) {
            return Err(SessionError::NotFound(session_id.to_string()));
        }
        let lines = lines
            .iter()
            .map(serde_json::to_string)
            .collect::<Result<Vec<String>, _>>()?;
        let written = path.clone();
        tokio::task::spawn_blocking(move || {
            let _held = lock(&lock_path)?;
            write(&written, &transcript, &lines)
        })
        .await
        .map_err(std::io::Error::other)??;
        // A delete that raced the write took the session: the record does
        // not outlive it.
        if !self.contains(session_id) {
            let _ = tokio::fs::remove_file(&path).await;
            return Err(SessionError::NotFound(session_id.to_string()));
        }
        Ok(())
    }

    /// The trace record of `session_id`: the lines that read, in order. A
    /// missing record is an empty one.
    pub async fn load_trace(&self, session_id: &str) -> TraceFile {
        let Ok(path) = trace_file_path_in(self.dir(), session_id) else {
            return TraceFile::default();
        };
        tokio::task::spawn_blocking(move || read_record(&path))
            .await
            .ok()
            .and_then(Result::ok)
            .map_or_else(TraceFile::default, |content| parse(&content))
    }
}

/// Add `lines` to the record at `path`, its lock held: appended, or, past
/// the bound, the whole cut back and written again. `transcript` names the
/// runs a cut keeps.
fn write(path: &Path, transcript: &Path, lines: &[String]) -> std::io::Result<()> {
    let existing = read_record(path)?;
    let mut held: HashSet<&str> = existing.lines().filter_map(version_key).collect();
    let mut text = String::new();
    if !existing.is_empty() && !existing.ends_with('\n') {
        text.push('\n');
    }
    let turn = prefix("turn");
    let mut turns = existing
        .lines()
        .filter(|line| line.starts_with(&turn))
        .count();
    for line in lines {
        if let Some(key) = version_key(line) {
            if !held.insert(key) {
                continue;
            }
        }
        turns += usize::from(line.starts_with(&turn));
        text.push_str(line);
        text.push('\n');
    }
    let size = u64::try_from(existing.len() + text.len()).unwrap_or(u64::MAX);
    if size <= TRACE_MAX_BYTES && turns <= TRACE_MAX_TURNS {
        let mut file = secure_storage::open_private_append(path)?;
        file.write_all(text.as_bytes())?;
        return file.flush();
    }
    let whole = existing + &text;
    let kept = trimmed(&whole, runs_in(transcript).as_ref());
    secure_storage::write_private_atomic(path, kept.as_bytes())
}

/// The record `content` cut back to [`TRIM_TO_PERCENT`] of its bound in
/// bytes and turns, counting every line it keeps: the newest turns whose run
/// is in `runs` (every run when the transcript could not be read), each with
/// the versions it refers to and what came after it. The newest such turn is
/// always kept: a record is never cut to nothing; its versions go first when
/// it alone is past the bound.
fn trimmed(content: &str, runs: Option<&HashSet<String>>) -> String {
    let file = parse(content);
    let line_of = |line: &TraceLine| serde_json::to_string(line).unwrap_or_default();
    let size = |line: &TraceLine| u64::try_from(line_of(line).len() + 1).unwrap_or(u64::MAX);
    // The last line of each run is the turn; a version's first line is it.
    let mut last: HashMap<&str, usize> = HashMap::new();
    let mut versions: HashMap<&str, usize> = HashMap::new();
    let mut after: HashMap<&str, u64> = HashMap::new();
    for (at, line) in file.lines.iter().enumerate() {
        match &line.entry {
            TraceEntry::Turn { run, .. } => {
                last.insert(run.as_str(), at);
            }
            TraceEntry::Version { key, .. } => {
                versions.entry(key.as_str()).or_insert(at);
            }
            TraceEntry::After { run, .. } => *after.entry(run.as_str()).or_default() += size(line),
        }
    }
    let max_bytes = TRACE_MAX_BYTES * TRIM_TO_PERCENT / 100;
    let max_turns = TRACE_MAX_TURNS * 3 / 4;
    let mut kept_turns: HashSet<usize> = HashSet::new();
    let mut kept_runs: HashSet<&str> = HashSet::new();
    let mut kept_versions: HashSet<&str> = HashSet::new();
    let mut bytes = 0u64;
    for (at, line) in file.lines.iter().enumerate().rev() {
        let TraceEntry::Turn { run, refs, .. } = &line.entry else {
            continue;
        };
        if last.get(run.as_str()) != Some(&at) || runs.is_some_and(|runs| !runs.contains(run)) {
            continue;
        }
        let first = kept_turns.is_empty();
        let own = size(line) + after.get(run.as_str()).copied().unwrap_or(0);
        let wanted: Vec<&str> = refs
            .iter()
            .map(String::as_str)
            .filter(|key| versions.contains_key(key) && !kept_versions.contains(key))
            .collect();
        let needs: u64 = wanted
            .iter()
            .map(|key| size(&file.lines[versions[key]]))
            .sum();
        if !first && (kept_turns.len() >= max_turns || bytes + own + needs > max_bytes) {
            break;
        }
        bytes += own;
        kept_turns.insert(at);
        kept_runs.insert(run.as_str());
        for key in wanted {
            let more = size(&file.lines[versions[key]]);
            // The newest turn alone past the bound keeps the versions that
            // fit; the rest are not kept, and its pages say so.
            if first && bytes + more > TRACE_MAX_BYTES {
                continue;
            }
            bytes += more;
            kept_versions.insert(key);
        }
    }
    let mut out = String::new();
    let mut written: HashSet<&str> = HashSet::new();
    for (at, line) in file.lines.iter().enumerate() {
        let keep = match &line.entry {
            TraceEntry::Turn { .. } => kept_turns.contains(&at),
            TraceEntry::After { run, .. } => kept_runs.contains(run.as_str()),
            TraceEntry::Version { key, .. } => {
                kept_versions.contains(key.as_str()) && written.insert(key.as_str())
            }
        };
        if keep {
            out.push_str(&line_of(line));
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests;
