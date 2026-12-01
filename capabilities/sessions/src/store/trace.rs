//! A session's trace record: `<id>.trace` beside its transcript, one JSON
//! line per [`TraceLine`], appended a turn at a time and bounded.
//!
//! The store keeps the lines and their bound and never reads a turn's body:
//! it reads the envelope (the turn's run, the versions it refers to). What
//! is redacted before it is written is the memory capability's to do.

use std::collections::{HashMap, HashSet};
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};

use capabilities_core::{TraceEntry, TraceFile, TraceLine, TRACE_VERSION};

use super::{is_valid_session_id, SessionError, SessionStore};

/// The most bytes a session's trace record holds before its oldest turns go.
pub const TRACE_MAX_BYTES: u64 = 2 * 1024 * 1024;
/// The most turns a session's trace record holds before its oldest go.
pub const TRACE_MAX_TURNS: usize = 100;
/// What a record past its bound is cut back to, as a share of the bound, so
/// the next turns do not each rewrite it.
const TRIM_TO_PERCENT: u64 = 75;

/// The file holding a session's trace record, `<id>.trace` beside its
/// transcript.
pub(super) fn trace_file_path_in(dir: &Path, session_id: &str) -> Result<PathBuf, SessionError> {
    if !is_valid_session_id(session_id) {
        return Err(SessionError::InvalidId(session_id.to_string()));
    }
    Ok(dir.join(format!("{session_id}.trace")))
}

/// Whether `line` is a turn's, read from its envelope's start alone (the
/// envelope is written `{"v":…,"kind":…` first).
fn is_turn_line(line: &str) -> bool {
    line.starts_with(&format!("{{\"v\":{TRACE_VERSION},\"kind\":\"turn\""))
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
            Ok(parsed) if parsed.v == TRACE_VERSION => file.lines.push(parsed),
            _ => file.skipped += 1,
        }
    }
    file
}

impl SessionStore {
    /// Append `lines` to the trace record of the saved session `session_id`
    /// in one write (a new line first when the file ends inside one, as a
    /// write cut short leaves it), then hold the record to its bound.
    /// [`SessionError::NotFound`] when no transcript is saved under the id.
    pub async fn append_trace(
        &self,
        session_id: &str,
        lines: &[TraceLine],
    ) -> Result<(), SessionError> {
        let path = trace_file_path_in(self.dir(), session_id)?;
        if !self.contains(session_id) {
            return Err(SessionError::NotFound(session_id.to_string()));
        }
        let mut text = String::new();
        for line in lines {
            text.push_str(&serde_json::to_string(line)?);
            text.push('\n');
        }
        let written = path.clone();
        let size = tokio::task::spawn_blocking(move || append(&written, &text))
            .await
            .map_err(std::io::Error::other)??;
        // A delete that raced the write took the session: the record does
        // not outlive it.
        if !self.contains(session_id) {
            let _ = tokio::fs::remove_file(&path).await;
            return Err(SessionError::NotFound(session_id.to_string()));
        }
        if size > TRACE_MAX_BYTES || self.trace_turns(&path).await > TRACE_MAX_TURNS {
            self.trim_trace(session_id, &path).await?;
        }
        Ok(())
    }

    /// The trace record of `session_id`: the lines that read, in order. A
    /// missing record is an empty one.
    pub async fn load_trace(&self, session_id: &str) -> TraceFile {
        let Ok(path) = trace_file_path_in(self.dir(), session_id) else {
            return TraceFile::default();
        };
        match tokio::fs::read(&path).await {
            Ok(bytes) => parse(&String::from_utf8_lossy(&bytes)),
            Err(_) => TraceFile::default(),
        }
    }

    /// How many turn lines the record at `path` holds.
    async fn trace_turns(&self, path: &Path) -> usize {
        tokio::fs::read_to_string(path).await.map_or(0, |content| {
            content.lines().filter(|line| is_turn_line(line)).count()
        })
    }

    /// Cut the record back under its bound: the newest turns the transcript
    /// still holds, a turn given twice once (the later line), with the
    /// versions they refer to and what happened after them.
    async fn trim_trace(&self, session_id: &str, path: &Path) -> Result<(), SessionError> {
        let runs: HashSet<String> = self
            .load(session_id)
            .await?
            .iter()
            .filter_map(|message| message.run_id.as_deref().map(str::to_string))
            .collect();
        let content = tokio::fs::read_to_string(path).await?;
        let kept = trimmed(&content, &runs);
        let to = path.to_path_buf();
        tokio::task::spawn_blocking(move || {
            secure_storage::write_private_atomic(&to, kept.as_bytes())
        })
        .await
        .map_err(std::io::Error::other)??;
        if !self.contains(session_id) {
            let _ = tokio::fs::remove_file(path).await;
        }
        Ok(())
    }
}

/// The record `content` cut back to [`TRIM_TO_PERCENT`] of its bound,
/// keeping the newest turns whose run is in `runs`.
fn trimmed(content: &str, runs: &HashSet<String>) -> String {
    let file = parse(content);
    let line_of = |line: &TraceLine| serde_json::to_string(line).unwrap_or_default();
    // The last line of each run is the turn.
    let mut last: HashMap<&str, usize> = HashMap::new();
    for (at, line) in file.lines.iter().enumerate() {
        if let TraceEntry::Turn { run, .. } = &line.entry {
            last.insert(run.as_str(), at);
        }
    }
    let max_bytes = TRACE_MAX_BYTES * TRIM_TO_PERCENT / 100;
    let max_turns =
        usize::try_from(u64::try_from(TRACE_MAX_TURNS).unwrap_or(u64::MAX) * TRIM_TO_PERCENT / 100)
            .unwrap_or(TRACE_MAX_TURNS);
    let mut kept_turns: HashSet<usize> = HashSet::new();
    let mut kept_runs: HashSet<&str> = HashSet::new();
    let mut refs: HashSet<&str> = HashSet::new();
    let mut bytes = 0u64;
    for (at, line) in file.lines.iter().enumerate().rev() {
        let TraceEntry::Turn { run, refs: its, .. } = &line.entry else {
            continue;
        };
        if last.get(run.as_str()) != Some(&at) || !runs.contains(run) {
            continue;
        }
        let size = u64::try_from(line_of(line).len()).unwrap_or(u64::MAX);
        if kept_turns.len() >= max_turns || bytes + size > max_bytes {
            break;
        }
        bytes += size;
        kept_turns.insert(at);
        kept_runs.insert(run.as_str());
        refs.extend(its.iter().map(String::as_str));
    }
    let mut versions: HashSet<&str> = HashSet::new();
    let mut out = String::new();
    for (at, line) in file.lines.iter().enumerate() {
        let keep = match &line.entry {
            TraceEntry::Turn { .. } => kept_turns.contains(&at),
            TraceEntry::After { run, .. } => kept_runs.contains(run.as_str()),
            TraceEntry::Version { key, .. } => refs.contains(key.as_str()) && versions.insert(key),
        };
        if keep {
            out.push_str(&line_of(line));
            out.push('\n');
        }
    }
    out
}

/// Append `text` to the file at `path`, owner-only, on a line of its own;
/// the file's size after it.
fn append(path: &Path, text: &str) -> std::io::Result<u64> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true).append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    let len = file.metadata()?.len();
    let mut whole = String::new();
    if len > 0 {
        let mut last = [0u8; 1];
        file.seek(SeekFrom::Start(len - 1))?;
        file.read_exact(&mut last)?;
        if last[0] != b'\n' {
            whole.push('\n');
        }
    }
    whole.push_str(text);
    file.write_all(whole.as_bytes())?;
    file.flush()?;
    Ok(file.metadata()?.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn turn(run: &str, refs: &[&str], pad: usize) -> TraceLine {
        TraceLine::new(TraceEntry::Turn {
            run: run.to_string(),
            refs: refs.iter().map(|key| (*key).to_string()).collect(),
            body: json!({ "pad": "x".repeat(pad) }),
        })
    }

    fn version(key: &str) -> TraceLine {
        TraceLine::new(TraceEntry::Version {
            key: key.to_string(),
            body: json!({ "text": key }),
        })
    }

    fn runs(lines: &str) -> Vec<String> {
        parse(lines)
            .lines
            .iter()
            .filter_map(|line| match &line.entry {
                TraceEntry::Turn { run, .. } => Some(run.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_turn_line_is_known_by_its_envelope_alone() {
        let line = serde_json::to_string(&turn("r", &[], 0)).unwrap();
        assert!(is_turn_line(&line), "{line}");
        assert!(!is_turn_line(
            &serde_json::to_string(&version("k")).unwrap()
        ));
    }

    #[test]
    fn what_does_not_read_is_counted_and_passed_over() {
        let good = serde_json::to_string(&turn("r", &[], 0)).unwrap();
        let other = good.replace("\"v\":1", "\"v\":99");
        let content = format!("{good}\nnot json\n{other}\n{{\"v\":1,\"kind\":\"turn\"\n");
        let file = parse(&content);
        assert_eq!(file.lines.len(), 1);
        assert_eq!(file.skipped, 3);
    }

    #[test]
    fn a_trim_keeps_the_newest_turns_the_transcript_holds_and_what_they_refer_to() {
        let lines = [
            version("a"),
            turn("one", &["a"], 0),
            version("b"),
            turn("gone", &["b"], 0),
            turn("two", &["a"], 0),
            turn("two", &["a"], 0),
        ];
        let content: String = lines
            .iter()
            .map(|line| serde_json::to_string(line).unwrap() + "\n")
            .collect();
        let held: HashSet<String> = ["one", "two"].iter().map(ToString::to_string).collect();
        let kept = trimmed(&content, &held);
        assert_eq!(
            runs(&kept),
            ["one", "two"],
            "a turn given twice is kept once"
        );
        assert!(kept.contains("\"key\":\"a\""));
        assert!(!kept.contains("\"key\":\"b\""), "{kept}");
    }

    #[test]
    fn a_trim_lets_the_oldest_turns_go_past_the_bound() {
        let pad = usize::try_from(TRACE_MAX_BYTES / 10).unwrap();
        let names: Vec<String> = (0..12).map(|n| format!("r{n}")).collect();
        let content: String = names
            .iter()
            .map(|run| serde_json::to_string(&turn(run, &[], pad)).unwrap() + "\n")
            .collect();
        let held: HashSet<String> = names.iter().cloned().collect();
        let kept = runs(&trimmed(&content, &held));
        assert!(kept.len() < 8, "{kept:?}");
        assert_eq!(kept.last().map(String::as_str), Some("r11"));
    }

    #[test]
    fn an_append_starts_on_a_line_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.trace");
        std::fs::write(&path, "{\"v\":1,\"kind\":\"tu").unwrap();
        let line = serde_json::to_string(&turn("r", &[], 0)).unwrap() + "\n";
        append(&path, &line).unwrap();
        let file = parse(&std::fs::read_to_string(&path).unwrap());
        assert_eq!((file.lines.len(), file.skipped), (1, 1));
    }
}
