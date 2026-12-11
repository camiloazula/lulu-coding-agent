//! Shared vocabulary for spilled (offloaded) bulk content.
//!
//! The agent spills oversized tool results — and oversized final answers —
//! to files under the workspace, keeping only a bounded excerpt plus a
//! pointer marker in context. Several parties must agree on that pointer's
//! exact shape: the agent writes it (`agent::tool_offload`), the budget
//! shedder preserves its path when stubbing stale results
//! ([`crate::budget::shed_stale_tool_results`]), the session manifest keeps
//! every spill indexed on disk so the memory capability can re-surface it
//! after compaction, and capability-grounding checks final answers against
//! what was actually seen vs. spilled.
//!
//! This module is that single source of truth for the marker text and the
//! manifest line format. WHERE a session's spills live is not decided here:
//! every function takes the [`SessionLayout`] the session-memory resource
//! hands out.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::workspace_fs;
use crate::SessionLayout;

mod freshness;

pub use freshness::{
    capture_deliverable_basis, capture_tool_basis, content_sha256, finish_provenance,
    finish_provenance_with_lineage, DependencyKind, DependencySnapshot, FreshnessBasis,
    FreshnessEvaluator, FreshnessStatus, SpillProvenance,
};

/// Hard reader ceiling for the workspace-controlled manifest. The writer
/// normally prunes around 256 KiB; this extra headroom accommodates the append
/// that crosses its threshold without allowing an arbitrary file to be read
/// into memory on every model request.
const MANIFEST_READ_MAX_BYTES: u64 = 512 * 1024;
const SPILL_ENTRY_VERSION: u32 = 2;
/// Cap on the manifest before a locked append prunes it back.
const MANIFEST_MAX_BYTES: u64 = 256 * 1024;
/// Bounded tail read used when pruning a workspace-controlled manifest.
const MANIFEST_TAIL_READ_BYTES: u64 = 512 * 1024;
/// How many newest manifest lines a prune keeps.
const MANIFEST_KEEP_LINES: usize = 200;
/// Cross-process manifest lock wait before skipping the best-effort append.
const MANIFEST_LOCK_TIMEOUT: Duration = Duration::from_millis(250);
const MANIFEST_LOCK_RETRY: Duration = Duration::from_millis(10);

/// Process-local tie-breaker for manifest record IDs created in the same
/// clock tick.
static MANIFEST_RECORD_SEQ: AtomicU64 = AtomicU64::new(0);

/// The `tool` recorded in a [`SpillEntry`] for a spilled assistant
/// deliverable (a final answer), which has no real tool behind it.
pub const DELIVERABLE_TOOL: &str = "assistant";

/// Whether `session_id` is safe as one workspace path component.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn is_safe_session_id(session_id: &str) -> bool {
    !session_id.is_empty()
        && session_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

// ── Offload budget ──────────────────────────────────────────────────────────
//
// When a result spills is policy the agent applies and grounding must agree
// with (a result under the budget reached the model whole), so it lives here
// beside the marker and manifest vocabulary.

/// Upper bound on the offload threshold — the value used for large-context
/// models. Smaller windows scale below this via [`offload_budget`]. Tuned so
/// most tool results stay verbatim (`bash echo`, small `read`s, the JSON
/// envelopes from `ast_search` / `repo_map` / `web_*`) but a 4k+-char file dump
/// or `find` listing gets the offload treatment.
pub const OFFLOAD_THRESHOLD: usize = 4000;

/// Floor for the scaled threshold, so even a tiny-window model keeps enough of
/// each result to be useful rather than offloading almost everything.
pub(crate) const MIN_OFFLOAD_THRESHOLD: usize = 1000;

/// Chars of the head kept verbatim at the default (cap) threshold; the active
/// view derives its head as half the in-effect threshold. Head is skewed larger
/// than the tail because most tool outputs lead with the most-useful info
/// (file start, first matches, recent listings).
pub const HEAD_CHARS: usize = OFFLOAD_THRESHOLD / 2;

/// Chars of the tail kept verbatim at the default (cap) threshold. Insurance
/// for outputs that put summary lines at the end (`cargo test` summary, etc.).
pub const TAIL_CHARS: usize = OFFLOAD_THRESHOLD / 4;

/// The offload budget of a window alone: [`crate::budget::WindowPlan::offload_chars`],
/// which holds the rule. For a caller that knows only a size; one with a
/// model or a context asks the plan for its limits and engine.
#[must_use]
pub fn offload_budget(context_window_tokens: usize) -> usize {
    crate::budget::WindowPlan::new(context_window_tokens).offload_chars
}

/// The deliverable (the assistant's answer) offload budget of a window alone:
/// [`crate::budget::WindowPlan::deliverable_offload_chars`].
#[must_use]
pub fn deliverable_offload_budget(context_window_tokens: usize) -> usize {
    crate::budget::WindowPlan::new(context_window_tokens).deliverable_offload_chars
}

// The marker is assembled from these pieces so format and parse can never
// drift apart. `MARKER_MID` doubles as the detection needle.
const MARKER_HEAD: &str = "[… ";
const MARKER_MID: &str = " chars truncated. Full output: ";
const MARKER_END: &str = ". Use the `read` tool on that path to view the omitted region.]";

/// The in-context pointer left where spilled content was cut out.
#[must_use]
pub fn offload_marker(omitted: usize, display_path: &str) -> String {
    format!("{MARKER_HEAD}{omitted}{MARKER_MID}{display_path}{MARKER_END}")
}

/// Extract the spill path from a body containing an [`offload_marker`].
/// Returns `None` when no marker is present (or the path region is
/// malformed) — callers treat that as "not spilled".
#[must_use]
pub fn parse_offload_marker(body: &str) -> Option<&str> {
    offload_marker_paths(body).next()
}

/// Every spill path an [`offload_marker`] in `body` names, in order: what a
/// request already shows the model of its spills.
pub fn offload_marker_paths(body: &str) -> impl Iterator<Item = &str> {
    body.match_indices(MARKER_MID).filter_map(move |(at, _)| {
        let rest = &body[at + MARKER_MID.len()..];
        let path = &rest[..rest.find(MARKER_END)?];
        (!path.is_empty() && !path.contains('\n')).then_some(path)
    })
}

/// One spilled file, as recorded in the manifest. `head_chars`/`tail_chars`
/// are the excerpt sizes that stayed verbatim in context — everything
/// between them is the region the model has NEVER seen unless it `read` the
/// spill file (what grounding's R11 checks quotes against).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpillEntry {
    /// JSONL schema version. Missing in legacy manifests; new writes stamp the
    /// current version so future migrations can distinguish shapes.
    #[serde(default = "legacy_spill_entry_version")]
    pub version: u32,
    /// Unique identity of this manifest append. Older manifests deserialize
    /// this as empty; newly written entries always populate it.
    #[serde(default)]
    pub record_id: String,
    /// Stable conversation/session identity that owns this spill. Empty only
    /// for manifests written by older lulu versions.
    #[serde(default)]
    pub session_id: String,
    /// Agent-run identity that owns this spill. Empty only for manifests
    /// written by older lulu versions.
    #[serde(default)]
    pub run_id: String,
    /// Tool-call id (or content hash for deliverables) — the spill filename stem.
    pub call_id: String,
    /// Tool that produced the content; [`DELIVERABLE_TOOL`] for final answers.
    pub tool: String,
    /// Workspace-relative path of the spill file.
    pub path: String,
    /// Total content size, in chars.
    pub total_chars: usize,
    /// Chars kept verbatim at the start of the in-context view.
    pub head_chars: usize,
    /// Chars kept verbatim at the end of the in-context view.
    pub tail_chars: usize,
    /// First line of the content (capped) — a scannable hook for the
    /// per-request manifest block.
    pub first_line: String,
    /// Generation-time provenance and dependency fingerprints. Absent for v1
    /// manifests, which evaluate as `Unknown` rather than being trusted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<SpillProvenance>,
}

/// Borrowed data for one just-written spill. The manifest writer turns this
/// into the canonical versioned [`SpillEntry`] and owns record identity,
/// excerpt accounting, serialization, locking, and retention. The owning
/// session is the [`SessionLayout`] the record is written under.
#[derive(Debug, Clone)]
pub struct SpillRecord<'a> {
    pub run_id: &'a str,
    pub call_id: &'a str,
    pub tool: &'a str,
    pub path: &'a str,
    pub content: &'a str,
    pub excerpt_threshold: usize,
    pub provenance: Option<SpillProvenance>,
}

fn legacy_spill_entry_version() -> u32 {
    1
}

impl SpillEntry {
    /// The entry as one manifest line (no trailing newline). `None` only on
    /// a serialization failure, which the plain-struct shape can't produce
    /// in practice — callers skip the append rather than erroring.
    #[must_use]
    pub fn to_line(&self) -> Option<String> {
        serde_json::to_string(self).ok()
    }
}

impl SpillRecord<'_> {
    fn into_entry(self, session_id: &str) -> SpillEntry {
        SpillEntry {
            version: SPILL_ENTRY_VERSION,
            record_id: manifest_record_id(),
            session_id: session_id.to_string(),
            run_id: self.run_id.to_string(),
            call_id: self.call_id.to_string(),
            tool: self.tool.to_string(),
            path: self.path.to_string(),
            total_chars: self.content.chars().count(),
            head_chars: self.excerpt_threshold / 2,
            tail_chars: self.excerpt_threshold / 4,
            first_line: first_line(self.content, 120),
            provenance: self.provenance,
        }
    }
}

/// Append one spill to its session manifest. This is deliberately
/// best-effort: a manifest is an index and must never gate delivery of a tool
/// result or final answer. Failures and lock timeouts are logged and swallowed.
pub async fn record_spill(workspace: &Path, layout: &SessionLayout, record: SpillRecord<'_>) {
    let Some(line) = record.into_entry(&layout.session_id).to_line() else {
        return;
    };

    let Some(manifest_dir) = layout.manifest.parent() else {
        return;
    };
    let Some(manifest_name) = layout.manifest.file_name() else {
        return;
    };
    let manifest_parent =
        match workspace_fs::ensure_dir_nofollow_async(workspace, manifest_dir, "spill").await {
            Ok(dir) => dir,
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    path = %manifest_dir.display(),
                    "unsafe spill-manifest parent"
                );
                return;
            }
        };
    let manifest = manifest_parent.join(manifest_name);

    let mut payload = line;
    payload.push('\n');
    match append_manifest_locked(&manifest, payload).await {
        Ok(workspace_fs::LockedJsonlOutcome::Appended) => {}
        Ok(workspace_fs::LockedJsonlOutcome::LockTimeout) => {
            tracing::warn!(
                path = %manifest.display(),
                timeout_ms = MANIFEST_LOCK_TIMEOUT.as_millis(),
                "spill-manifest append skipped because the lock is busy"
            );
        }
        Err(error) => {
            tracing::warn!(
                error = %error,
                path = %manifest.display(),
                "spill-manifest append failed"
            );
        }
    }
}

/// Manifest retention and locking settings. Exposed so invariant tests and
/// maintenance tooling can exercise the exact same locked transaction with a
/// larger contention budget while retaining the canonical prune policy.
#[must_use]
pub fn manifest_write_options(lock_timeout: Duration) -> workspace_fs::LockedJsonlOptions {
    workspace_fs::LockedJsonlOptions {
        lock_file_name: "manifest.lock",
        max_bytes: MANIFEST_MAX_BYTES,
        tail_read_bytes: MANIFEST_TAIL_READ_BYTES,
        keep_lines: MANIFEST_KEEP_LINES,
        lock_timeout,
        retry_interval: MANIFEST_LOCK_RETRY,
    }
}

/// Fresh identity for one agent run. It shares the manifest record generator,
/// so run and record identities remain unique across same-tick appends.
#[must_use]
pub fn new_run_id() -> String {
    format!("run-{}", manifest_record_id())
}

/// A stable identity for one manifest append. The timestamp distinguishes
/// process restarts; PID and the atomic sequence distinguish concurrent or
/// same-tick appends within a process.
fn manifest_record_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let seq = MANIFEST_RECORD_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{nanos:x}-{:x}-{seq:x}", std::process::id())
}

/// Append one manifest record while holding a workspace-global, cross-process
/// lock. Retention pruning happens on the same locked file handle, so another
/// lulu run cannot lose an entry between a stale read and truncate.
async fn append_manifest_locked(
    manifest: &Path,
    payload: String,
) -> std::io::Result<workspace_fs::LockedJsonlOutcome> {
    let manifest = manifest.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let options = manifest_write_options(MANIFEST_LOCK_TIMEOUT);
        workspace_fs::append_jsonl_locked(&manifest, &payload, &options)
    })
    .await
    .map_err(|error| std::io::Error::other(error.to_string()))?
}

/// Parse manifest contents (JSONL, newest last). Invalid or blank lines are
/// skipped — a torn final line from a crashed append must not poison the rest
/// of the manifest — but invalid lines are counted and warned instead of
/// disappearing silently.
#[must_use]
pub fn parse_manifest(contents: &str) -> Vec<SpillEntry> {
    let mut invalid = 0usize;
    let entries = contents
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() {
                return None;
            }
            if let Ok(entry) = serde_json::from_str(line) {
                Some(entry)
            } else {
                invalid += 1;
                None
            }
        })
        .collect();
    if invalid > 0 {
        tracing::warn!(invalid, "skipped unparseable spill manifest lines");
    }
    entries
}

/// First line of `s`, capped at `max_chars` chars — the manifest's
/// scannable summary hook.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn first_line(s: &str, max_chars: usize) -> String {
    s.lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(max_chars)
        .collect()
}

/// Read one session's manifest through the no-follow workspace boundary.
pub fn read_manifest_nofollow(workspace: &Path, layout: &SessionLayout) -> std::io::Result<String> {
    use std::io::Read as _;

    let file = workspace_fs::open_file_nofollow(workspace, &layout.manifest, "spill-read")?;
    if file.metadata()?.len() > MANIFEST_READ_MAX_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "spill manifest exceeds the read limit",
        ));
    }
    let mut contents = String::new();
    file.take(MANIFEST_READ_MAX_BYTES + 1)
        .read_to_string(&mut contents)?;
    Ok(contents)
}

/// Length of a spill file of `layout`'s session, without following symlinks.
pub fn spill_file_len_nofollow(
    workspace: &Path,
    layout: &SessionLayout,
    relative: &str,
) -> std::io::Result<u64> {
    if !layout.is_spill_path(relative) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid spill path",
        ));
    }
    Ok(
        workspace_fs::open_file_nofollow(workspace, Path::new(relative), "spill-read")?
            .metadata()?
            .len(),
    )
}

/// Read a spill file of `layout`'s session through the no-follow workspace
/// boundary.
pub fn read_spill_nofollow(
    workspace: &Path,
    layout: &SessionLayout,
    relative: &str,
) -> std::io::Result<String> {
    use std::io::Read as _;

    if !layout.is_spill_path(relative) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid spill path",
        ));
    }
    let mut file = workspace_fs::open_file_nofollow(workspace, Path::new(relative), "spill-read")?;
    let mut contents = String::new();
    file.read_to_string(&mut contents)?;
    Ok(contents)
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    #[test]
    fn marker_round_trips_through_parse() {
        let path = ".lulu/sessions/session-7/tool-cache/call-7.txt";
        let m = offload_marker(1234, path);
        assert_eq!(parse_offload_marker(&m), Some(path));
        // Embedded in surrounding head/tail text, still parses.
        let body = format!("head bytes\n\n{m}\n\ntail bytes");
        assert_eq!(parse_offload_marker(&body), Some(path));
    }

    #[test]
    fn every_marker_of_a_body_is_found() {
        let a = offload_marker(5, ".lulu/sessions/s/tool-cache/a.txt");
        let b = offload_marker(9, ".lulu/sessions/s/tool-cache/b.txt");
        let torn = "[… 5 chars truncated. Full output: \n.x. Use the `read` tool on that path to view the omitted region.]";
        let body = format!("{a}\n{torn}\nmiddle\n{b}");
        assert_eq!(
            offload_marker_paths(&body).collect::<Vec<_>>(),
            [
                ".lulu/sessions/s/tool-cache/a.txt",
                ".lulu/sessions/s/tool-cache/b.txt"
            ]
        );
        assert_eq!(offload_marker_paths("no marker").count(), 0);
    }

    #[test]
    fn parse_rejects_non_markers() {
        assert_eq!(parse_offload_marker("no marker here"), None);
        assert_eq!(parse_offload_marker(""), None);
        // A marker whose path region is empty or torn across lines is
        // rejected rather than mis-parsed.
        let torn = "[… 5 chars truncated. Full output: \n.x. Use the `read` tool on that path to view the omitted region.]";
        assert_eq!(parse_offload_marker(torn), None);
    }

    #[test]
    fn manifest_lines_round_trip_and_skip_garbage() {
        let e = SpillEntry {
            version: 1,
            record_id: "record-9".into(),
            session_id: "session-9".into(),
            run_id: "run-9".into(),
            call_id: "call-9".into(),
            tool: "bash".into(),
            path: ".lulu/sessions/session-9/tool-cache/call-9.txt".into(),
            total_chars: 9000,
            head_chars: 2000,
            tail_chars: 1000,
            first_line: "running 47 tests".into(),
            provenance: None,
        };
        let line = e.to_line().unwrap();
        let contents = format!("not json\n{line}\n\n{{\"torn\":");
        let parsed = parse_manifest(&contents);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].call_id, "call-9");
        assert_eq!(parsed[0].tool, "bash");
        assert_eq!(parsed[0].total_chars, 9000);
        assert_eq!(parsed[0].version, 1);
    }

    #[test]
    fn legacy_manifest_entry_defaults_record_id() {
        let legacy = r#"{"call_id":"old","tool":"bash","path":".lulu/tool-cache/old.txt","total_chars":9,"head_chars":4,"tail_chars":2,"first_line":"old"}"#;
        let parsed = parse_manifest(legacy);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].version, 1);
        assert!(parsed[0].record_id.is_empty());
        assert!(parsed[0].session_id.is_empty());
        assert!(parsed[0].provenance.is_none());
        assert!(parsed[0].to_line().unwrap().contains(r#""version":1"#));
    }

    #[tokio::test]
    async fn record_spill_stamps_the_layout_session() {
        let workspace = tempfile::TempDir::new().unwrap();
        let layout = layout("session-stamp");
        record_spill(
            workspace.path(),
            &layout,
            SpillRecord {
                run_id: "run-1",
                call_id: "call-1",
                tool: "bash",
                path: ".lulu/sessions/session-stamp/tool-cache/run-1-call-1.txt",
                content: "line one\nline two",
                excerpt_threshold: 8,
                provenance: None,
            },
        )
        .await;
        let raw = read_manifest_nofollow(workspace.path(), &layout).unwrap();
        let entries = parse_manifest(&raw);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].session_id, "session-stamp");
        assert_eq!(entries[0].first_line, "line one");
        assert_eq!(entries[0].version, SPILL_ENTRY_VERSION);
    }

    #[test]
    fn first_line_caps_chars() {
        assert_eq!(first_line("hello\nworld", 10), "hello");
        assert_eq!(first_line(&"x".repeat(300), 5), "xxxxx");
        assert_eq!(first_line("", 5), "");
    }

    fn layout(session_id: &str) -> SessionLayout {
        SessionLayout::under(Path::new(".lulu/sessions"), session_id).unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn nofollow_readers_reject_symlinked_manifest_and_spill() {
        use std::os::unix::fs::symlink;

        let workspace = tempfile::TempDir::new().unwrap();
        let outside = tempfile::TempDir::new().unwrap();
        let layout = layout("session-symlink");
        let manifest = layout.manifest.clone();
        std::fs::create_dir_all(workspace.path().join(&layout.tool_cache)).unwrap();

        let outside_manifest = outside.path().join("manifest.jsonl");
        std::fs::write(&outside_manifest, "outside manifest").unwrap();
        symlink(&outside_manifest, workspace.path().join(&manifest)).unwrap();
        assert!(
            read_manifest_nofollow(workspace.path(), &layout).is_err(),
            "manifest reads must not follow a symlink outside the workspace"
        );

        std::fs::remove_file(workspace.path().join(&manifest)).unwrap();
        std::fs::write(workspace.path().join(&manifest), "").unwrap();
        let outside_spill = outside.path().join("secret.txt");
        std::fs::write(&outside_spill, "outside spill").unwrap();
        let relative = ".lulu/sessions/session-symlink/tool-cache/call-symlink.txt";
        symlink(&outside_spill, workspace.path().join(relative)).unwrap();
        assert!(
            spill_file_len_nofollow(workspace.path(), &layout, relative).is_err(),
            "spill metadata must not follow a symlink outside the workspace"
        );
        assert!(
            read_spill_nofollow(workspace.path(), &layout, relative).is_err(),
            "spill reads must not follow a symlink outside the workspace"
        );
    }

    #[test]
    fn manifest_reader_rejects_oversized_workspace_input() {
        let workspace = tempfile::TempDir::new().unwrap();
        let layout = layout("session-large");
        std::fs::create_dir_all(workspace.path().join(&layout.root)).unwrap();
        std::fs::write(
            workspace.path().join(&layout.manifest),
            vec![b'x'; MANIFEST_READ_MAX_BYTES as usize + 1],
        )
        .unwrap();

        let error = read_manifest_nofollow(workspace.path(), &layout).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    }
}
