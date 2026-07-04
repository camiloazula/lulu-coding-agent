//! Tool-output offloading: spill oversized tool results to disk so the
//! agent's working context doesn't get swamped during a multi-step
//! investigation.
//!
//! When a tool returns more than [`OFFLOAD_THRESHOLD`] chars, we:
//!
//! 1. Write the full output verbatim to
//!    `{workspace}/.lulu/sessions/{session_id}/tool-cache/{call_id}.txt`.
//! 2. Replace the in-context body with a head + marker + tail so the
//!    model sees the most-likely-useful bytes (start + end of the
//!    output) and a note pointing at the spill file.
//!
//! The model already has a `read` tool. The marker tells it the path.
//! If iteration N+3 actually needs the middle of iteration N+1's `find`
//! output, the model can call `read(".lulu/sessions/.../tool-cache/abc-123.txt")`
//! and pull it back in deliberately. Otherwise the spilled bytes cost
//! zero forward context.
//!
//! Within-turn relief, primarily — across turns, the engine's
//! `truncate_stale_assistant_chrome` already replaces stale tool-result
//! bodies with placeholders. This module addresses the case the
//! cross-turn stripping leaves alone: many tool calls inside a single
//! deep turn (e.g. an "explain this project" investigation).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use capabilities_core::{spill, workspace_dirs, workspace_fs};
use tracing::warn;

/// Upper bound on the offload threshold — the value used for large-context
/// models. Smaller windows scale below this via [`offload_budget`]. Tuned so
/// most tool results stay verbatim (`bash echo`, small `read`s, the JSON
/// envelopes from `ast_search` / `repo_map` / `web_*`) but a 4k+-char file dump
/// or `find` listing gets the offload treatment.
pub const OFFLOAD_THRESHOLD: usize = 4000;

/// Floor for the scaled threshold, so even a tiny-window model keeps enough of
/// each result to be useful rather than offloading almost everything.
const MIN_OFFLOAD_THRESHOLD: usize = 1000;

/// Approximate chars per token, for turning a context-window token budget into
/// a char budget. Conservative (English code/text trends ~3.5–4 chars/token).
const CHARS_PER_TOKEN: usize = 4;

/// Chars of the head kept verbatim at the default (cap) threshold; the active
/// view derives its head as half the in-effect threshold. Head is skewed larger
/// than the tail because most tool outputs lead with the most-useful info
/// (file start, first matches, recent listings).
pub const HEAD_CHARS: usize = OFFLOAD_THRESHOLD / 2;

/// Chars of the tail kept verbatim at the default (cap) threshold. Insurance
/// for outputs that put summary lines at the end (`cargo test` summary, etc.).
pub const TAIL_CHARS: usize = OFFLOAD_THRESHOLD / 4;

/// The offload threshold scaled to a model's context window: a single tool
/// result shouldn't be allowed to occupy more than ~1/8 of the window, but is
/// never larger than [`OFFLOAD_THRESHOLD`] (the big-window cap) nor smaller
/// than [`MIN_OFFLOAD_THRESHOLD`]. So a 4k-token local model offloads far
/// sooner than a 200k cloud model, keeping a small window from being swamped by
/// one large result.
#[must_use]
pub fn offload_budget(context_window_tokens: usize) -> usize {
    let eighth = context_window_tokens.saturating_mul(CHARS_PER_TOKEN) / 8;
    eighth.clamp(MIN_OFFLOAD_THRESHOLD, OFFLOAD_THRESHOLD)
}

/// Cap on the manifest file before an append prunes it back — keeps a
/// long-lived workspace's manifest from growing without bound.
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

/// Offload `result` if it exceeds [`OFFLOAD_THRESHOLD`] chars.
///
/// On success returns a `head + marker + tail` view of the original,
/// with a path the model can re-read via the `read` tool. On any
/// filesystem error (no workspace, mkdir fails, write fails) the
/// original `result` is returned unchanged — offloading is best-effort,
/// never blocks tool execution.
///
/// Takes `result` by value (not `&str`) so the by-far-most-common case —
/// the result is under `threshold` and passes straight through — is a move,
/// not a byte-for-byte copy; only the truncate-and-spill path allocates.
pub async fn offload_if_large(
    call_id: &str,
    tool: &str,
    result: String,
    threshold: usize,
    session_id: &str,
    run_id: &str,
) -> String {
    let Some(workspace) = workspace_dirs().into_iter().next() else {
        // No sandbox capability registered yet → no workspace root we
        // can write to safely. Skip offloading.
        return result;
    };
    offload_if_large_to_for_run(
        &workspace, call_id, tool, result, threshold, session_id, run_id,
    )
    .await
}

/// Same as [`offload_if_large`] but with an explicit workspace root.
/// Used by tests and any caller that needs to override the location.
pub async fn offload_if_large_to(
    workspace: &Path,
    call_id: &str,
    tool: &str,
    result: String,
    threshold: usize,
) -> String {
    offload_if_large_to_for_run(
        workspace,
        call_id,
        tool,
        result,
        threshold,
        "test-session",
        "test-run",
    )
    .await
}

async fn offload_if_large_to_for_run(
    workspace: &Path,
    call_id: &str,
    tool: &str,
    result: String,
    threshold: usize,
    session_id: &str,
    run_id: &str,
) -> String {
    if result.chars().count() <= threshold {
        return result;
    }

    let Some(cache_subdir) = spill::cache_subdir(session_id) else {
        warn!(session_id, "invalid spill session id; offloading skipped");
        return result;
    };
    let cache_dir = match workspace_fs::ensure_dir_nofollow_async(workspace, &cache_subdir, "spill")
        .await
    {
        Ok(dir) => dir,
        Err(e) => {
            warn!(error = %e, path = %cache_subdir.display(), "unsafe tool-cache path; offloading skipped");
            return result;
        }
    };
    // tokio::fs runs the syscalls on the blocking pool, so the spill write can't
    // occupy the async worker running the run loop (the run loop is already
    // async here). Best-effort: any error returns the original result unchanged.
    // Provider call IDs commonly restart at values such as `call_1` in a new
    // turn or session. Include the unique run identity so persisted manifest
    // entries can never be silently retargeted by a later spill.
    let spill_path: PathBuf = cache_dir.join(spill_filename(run_id, call_id));

    if let Err(e) =
        workspace_fs::write_file_nofollow_async(&spill_path, result.as_bytes().to_vec(), "spill")
            .await
    {
        warn!(
            error = %e,
            path = %spill_path.display(),
            "tool-cache write failed; offloading skipped"
        );
        return result;
    }

    // Path shown to the model is workspace-relative when possible —
    // matches the rest of the agent's path conventions and avoids
    // leaking absolute system paths into the context.
    let display_path = spill_path.strip_prefix(workspace).map_or_else(
        |_| spill_path.display().to_string(),
        |p| p.display().to_string(),
    );

    // Record the spill in the manifest so it stays reachable even after
    // compaction summarizes the in-history marker away (session-context
    // re-surfaces manifest entries per-request; grounding checks answers
    // against them). Best-effort, like the spill itself.
    record_spill(
        workspace,
        call_id,
        tool,
        &result,
        &display_path,
        threshold,
        (session_id, run_id),
    )
    .await;

    build_truncated_view(&result, &display_path, threshold)
}

/// Append a [`spill::SpillEntry`] for a just-written spill file to the
/// workspace manifest. Best-effort: any failure is logged and swallowed —
/// the manifest is an index, never a gate on tool execution.
async fn record_spill(
    workspace: &Path,
    call_id: &str,
    tool: &str,
    content: &str,
    display_path: &str,
    threshold: usize,
    scope: (&str, &str),
) {
    let (session_id, run_id) = scope;
    let entry = spill::SpillEntry {
        version: 1,
        record_id: manifest_record_id(),
        session_id: session_id.to_string(),
        run_id: run_id.to_string(),
        call_id: call_id.to_string(),
        tool: tool.to_string(),
        path: display_path.to_string(),
        total_chars: content.chars().count(),
        head_chars: threshold / 2,
        tail_chars: threshold / 4,
        first_line: spill::first_line(content, 120),
    };
    let Some(line) = entry.to_line() else { return };

    let Some(session_root) = spill::session_root(session_id) else {
        warn!(
            session_id,
            "invalid spill session id; manifest append skipped"
        );
        return;
    };
    let manifest_parent =
        match workspace_fs::ensure_dir_nofollow_async(workspace, &session_root, "spill").await {
            Ok(dir) => dir,
            Err(e) => {
                warn!(error = %e, path = %session_root.display(), "unsafe spill-manifest parent");
                return;
            }
        };
    let manifest = manifest_parent.join("manifest.jsonl");

    let mut payload = line;
    payload.push('\n');
    match append_manifest_locked(&manifest, payload).await {
        Ok(workspace_fs::LockedJsonlOutcome::Appended) => {}
        Ok(workspace_fs::LockedJsonlOutcome::LockTimeout) => {
            warn!(
                path = %manifest.display(),
                timeout_ms = MANIFEST_LOCK_TIMEOUT.as_millis(),
                "spill-manifest append skipped because the lock is busy"
            );
        }
        Err(e) => {
            warn!(error = %e, path = %manifest.display(), "spill-manifest append failed");
        }
    }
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

pub fn new_run_id() -> String {
    format!("run-{}", manifest_record_id())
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
        let options = workspace_fs::LockedJsonlOptions {
            lock_file_name: "manifest.lock",
            max_bytes: MANIFEST_MAX_BYTES,
            tail_read_bytes: MANIFEST_TAIL_READ_BYTES,
            keep_lines: MANIFEST_KEEP_LINES,
            lock_timeout: MANIFEST_LOCK_TIMEOUT,
            retry_interval: MANIFEST_LOCK_RETRY,
        };
        workspace_fs::append_jsonl_locked(&manifest, &payload, &options)
    })
    .await
    .map_err(|e| std::io::Error::other(e.to_string()))?
}

/// Spill an oversized final answer (a deliverable) to the active session's
/// workspace artifact directory, returning the head + marker + tail view to
/// keep in durable history. The user already received the full text through
/// the event stream — only the forward-context copy shrinks. `None` when the
/// text is within `threshold` or on any filesystem error (best-effort: the
/// caller keeps the full text in history then).
///
/// The filename is content-addressed (`answer-{hash}.md`), so a bounced-and-
/// re-finished identical answer overwrites its own artifact instead of
/// accumulating duplicates.
pub async fn spill_deliverable(
    text: &str,
    threshold: usize,
    session_id: &str,
    run_id: &str,
) -> Option<String> {
    let workspace = workspace_dirs().into_iter().next()?;
    spill_deliverable_to_for_run(&workspace, text, threshold, session_id, run_id).await
}

/// Same as [`spill_deliverable`] but with an explicit workspace root.
pub async fn spill_deliverable_to(
    workspace: &Path,
    text: &str,
    threshold: usize,
) -> Option<String> {
    spill_deliverable_to_for_run(workspace, text, threshold, "test-session", "test-run").await
}

async fn spill_deliverable_to_for_run(
    workspace: &Path,
    text: &str,
    threshold: usize,
    session_id: &str,
    run_id: &str,
) -> Option<String> {
    if text.chars().count() <= threshold {
        return None;
    }

    let artifacts_subdir = spill::artifacts_subdir(session_id)?;
    let dir = match workspace_fs::ensure_dir_nofollow_async(workspace, &artifacts_subdir, "spill")
        .await
    {
        Ok(dir) => dir,
        Err(e) => {
            warn!(error = %e, path = %artifacts_subdir.display(), "unsafe artifacts path; spill skipped");
            return None;
        }
    };

    let stem = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        text.hash(&mut h);
        format!("answer-{:016x}", h.finish())
    };
    let path = dir.join(format!("{stem}.md"));
    if let Err(e) =
        workspace_fs::write_file_nofollow_async(&path, text.as_bytes().to_vec(), "spill").await
    {
        warn!(error = %e, path = %path.display(), "artifact write failed; spill skipped");
        return None;
    }

    let display_path = path
        .strip_prefix(workspace)
        .map_or_else(|_| path.display().to_string(), |p| p.display().to_string());
    record_spill(
        workspace,
        &stem,
        spill::DELIVERABLE_TOOL,
        text,
        &display_path,
        threshold,
        (session_id, run_id),
    )
    .await;

    Some(build_truncated_view(text, &display_path, threshold))
}

/// Build the head + marker + tail view. Pure string work — extracted
/// so tests can exercise it without filesystem. Head/tail are derived from the
/// active `threshold` (half / quarter), so a smaller window keeps proportionally
/// less verbatim.
fn build_truncated_view(result: &str, display_path: &str, threshold: usize) -> String {
    let head_chars = threshold / 2;
    let tail_chars = threshold / 4;
    let total = result.chars().count();
    let head: String = result.chars().take(head_chars).collect();
    let tail_start = total.saturating_sub(tail_chars);
    let tail: String = result.chars().skip(tail_start).collect();
    let omitted = total.saturating_sub(head_chars).saturating_sub(tail_chars);

    // The marker is the shared `capabilities_core::spill` format — the budget
    // shedder parses it back out to keep the spill path when stubbing.
    let marker = spill::offload_marker(omitted, display_path);
    format!("{head}\n\n{marker}\n\n{tail}")
}

/// Make a `call_id` safe to use as a filename. Tool-call ids from
/// providers are usually short alphanumeric / hyphenated strings, but
/// we defensively strip anything unusual. Filename never includes
/// path separators, leading dots, or whitespace.
fn sanitize_call_id(id: &str) -> String {
    let mut out: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() {
        out.push_str("unknown");
    }
    // Cap the filename length to keep the path well below typical FS
    // limits — long ids from some providers are wasteful but harmless.
    if out.len() > 80 {
        out.truncate(80);
    }
    out
}

fn spill_filename(run_id: &str, call_id: &str) -> String {
    format!(
        "{}-{}.txt",
        sanitize_call_id(run_id),
        sanitize_call_id(call_id)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn offload_budget_scales_with_window_and_clamps() {
        // Large window → capped at the default.
        assert_eq!(offload_budget(200_000), OFFLOAD_THRESHOLD);
        // Small local window (4096 * 4 / 8 = 2048) → scaled below the cap.
        assert_eq!(offload_budget(4096), 2048);
        // Near-zero window → clamped up to the floor.
        assert_eq!(offload_budget(0), MIN_OFFLOAD_THRESHOLD);
    }

    #[tokio::test]
    async fn small_output_passes_through_unchanged() {
        let dir = TempDir::new().unwrap();
        let small = "fn main() {}";
        let out = offload_if_large_to(
            dir.path(),
            "call-1",
            "bash",
            small.to_string(),
            OFFLOAD_THRESHOLD,
        )
        .await;
        assert_eq!(out, small);
        // No file written.
        assert!(!dir
            .path()
            .join(spill::cache_subdir("test-session").unwrap())
            .join(spill_filename("test-run", "call-1"))
            .exists());
    }

    #[tokio::test]
    async fn at_threshold_passes_through() {
        let dir = TempDir::new().unwrap();
        let exactly = "a".repeat(OFFLOAD_THRESHOLD);
        let out = offload_if_large_to(
            dir.path(),
            "call-2",
            "bash",
            exactly.clone(),
            OFFLOAD_THRESHOLD,
        )
        .await;
        assert_eq!(out, exactly);
    }

    #[tokio::test]
    async fn large_output_is_truncated_and_spilled() {
        let dir = TempDir::new().unwrap();
        let huge: String = (0..10_000)
            .map(|i| (b'A' + (i % 26) as u8) as char)
            .collect();
        let out = offload_if_large_to(
            dir.path(),
            "call-3",
            "bash",
            huge.clone(),
            OFFLOAD_THRESHOLD,
        )
        .await;

        // Spill file exists and has the original content.
        let spill = dir
            .path()
            .join(spill::cache_subdir("test-session").unwrap())
            .join(spill_filename("test-run", "call-3"));
        assert!(spill.exists(), "spill file must be written");
        let written = std::fs::read_to_string(&spill).unwrap();
        assert_eq!(written, huge);

        // Returned view is smaller than the original.
        assert!(out.chars().count() < huge.chars().count());

        // Returned view contains head + marker + tail signals.
        assert!(out.starts_with("ABCDEFG"), "head must lead the view");
        assert!(out.contains("truncated"));
        assert!(out.contains("read"));
        assert!(out.contains(".lulu/sessions/test-session/tool-cache/test-run-call-3.txt"));
    }

    #[tokio::test]
    async fn truncated_view_preserves_tail() {
        // Tail is the last TAIL_CHARS of the original; we verify by
        // building a string whose last bytes are recognisable.
        let dir = TempDir::new().unwrap();
        let mut input = "x".repeat(8000);
        input.push_str("HEADER_END_OF_RESULT");
        let out = offload_if_large_to(dir.path(), "call-4", "bash", input, OFFLOAD_THRESHOLD).await;
        assert!(out.ends_with("HEADER_END_OF_RESULT"));
    }

    #[test]
    fn build_truncated_view_omitted_count_is_accurate() {
        let input: String = "z".repeat(7000);
        let view = build_truncated_view(
            &input,
            ".lulu/sessions/test-session/tool-cache/x.txt",
            OFFLOAD_THRESHOLD,
        );
        let omitted = 7000 - HEAD_CHARS - TAIL_CHARS;
        assert!(view.contains(&format!("{omitted} chars truncated")));
    }

    #[test]
    fn sanitize_call_id_replaces_unsafe_chars() {
        assert_eq!(sanitize_call_id("call/01"), "call_01");
        assert_eq!(sanitize_call_id("a b c"), "a_b_c");
        assert_eq!(sanitize_call_id("../etc/passwd"), "___etc_passwd");
    }

    #[test]
    fn sanitize_call_id_preserves_safe_chars() {
        assert_eq!(
            sanitize_call_id("toolu_01abc-xyz_123"),
            "toolu_01abc-xyz_123"
        );
    }

    #[test]
    fn sanitize_call_id_handles_empty() {
        assert_eq!(sanitize_call_id(""), "unknown");
    }

    #[test]
    fn sanitize_call_id_caps_length() {
        let long = "a".repeat(200);
        let out = sanitize_call_id(&long);
        assert!(out.len() <= 80);
    }

    #[tokio::test]
    async fn spill_records_a_manifest_entry() {
        let dir = TempDir::new().unwrap();
        let huge = format!("first line of output\n{}", "y".repeat(9000));
        let _ = offload_if_large_to(dir.path(), "call-m1", "bash", huge, OFFLOAD_THRESHOLD).await;

        let manifest = dir
            .path()
            .join(spill::manifest_rel_path("test-session").unwrap());
        let contents = std::fs::read_to_string(&manifest).unwrap();
        let entries = spill::parse_manifest(&contents);
        assert_eq!(entries.len(), 1);
        let e = &entries[0];
        assert_eq!(e.call_id, "call-m1");
        assert_eq!(e.tool, "bash");
        assert_eq!(
            e.path,
            ".lulu/sessions/test-session/tool-cache/test-run-call-m1.txt"
        );
        assert_eq!(e.first_line, "first line of output");
        assert_eq!(e.head_chars, OFFLOAD_THRESHOLD / 2);
        assert_eq!(e.tail_chars, OFFLOAD_THRESHOLD / 4);
        assert!(e.total_chars > 9000);
    }

    #[tokio::test]
    async fn manifest_appends_accumulate_and_small_results_add_nothing() {
        let dir = TempDir::new().unwrap();
        let _ = offload_if_large_to(
            dir.path(),
            "call-m2",
            "bash",
            "z".repeat(9000),
            OFFLOAD_THRESHOLD,
        )
        .await;
        let _ = offload_if_large_to(
            dir.path(),
            "call-m3",
            "text_search",
            "q".repeat(9000),
            OFFLOAD_THRESHOLD,
        )
        .await;
        // Small result: no spill, no manifest line.
        let _ = offload_if_large_to(
            dir.path(),
            "call-m4",
            "bash",
            "tiny".to_string(),
            OFFLOAD_THRESHOLD,
        )
        .await;

        let contents = std::fs::read_to_string(
            dir.path()
                .join(spill::manifest_rel_path("test-session").unwrap()),
        )
        .unwrap();
        let entries = spill::parse_manifest(&contents);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].call_id, "call-m2");
        assert_eq!(entries[1].call_id, "call-m3");
        assert_eq!(entries[1].tool, "text_search");
    }

    #[tokio::test]
    async fn sessions_have_independent_manifests_and_spill_files() {
        let dir = TempDir::new().unwrap();
        let first = "a".repeat(9000);
        let second = "b".repeat(9000);
        offload_if_large_to_for_run(
            dir.path(),
            "call-1",
            "bash",
            first.clone(),
            OFFLOAD_THRESHOLD,
            "session-a",
            "run-a",
        )
        .await;
        offload_if_large_to_for_run(
            dir.path(),
            "call-1",
            "bash",
            second.clone(),
            OFFLOAD_THRESHOLD,
            "session-b",
            "run-b",
        )
        .await;

        let first_entries = spill::parse_manifest(
            &std::fs::read_to_string(
                dir.path()
                    .join(spill::manifest_rel_path("session-a").unwrap()),
            )
            .unwrap(),
        );
        let second_entries = spill::parse_manifest(
            &std::fs::read_to_string(
                dir.path()
                    .join(spill::manifest_rel_path("session-b").unwrap()),
            )
            .unwrap(),
        );
        assert_eq!(first_entries.len(), 1);
        assert_eq!(second_entries.len(), 1);
        assert_ne!(first_entries[0].path, second_entries[0].path);
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&first_entries[0].path)).unwrap(),
            first
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&second_entries[0].path)).unwrap(),
            second
        );
    }

    #[tokio::test]
    async fn oversized_manifest_is_pruned_to_newest_lines() {
        let dir = TempDir::new().unwrap();
        let manifest = dir
            .path()
            .join(spill::manifest_rel_path("test-session").unwrap());
        std::fs::create_dir_all(manifest.parent().unwrap()).unwrap();
        // A manifest well over the byte cap, with recognizable line ordering.
        let filler = "x".repeat(1500);
        let lines: Vec<String> = (0..1000)
            .map(|i| {
                spill::SpillEntry {
                    version: 1,
                    record_id: format!("record-{i}"),
                    session_id: "test-session".into(),
                    run_id: "old-run".into(),
                    call_id: format!("old-{i}"),
                    tool: "bash".into(),
                    path: format!(".lulu/sessions/test-session/tool-cache/old-{i}.txt"),
                    total_chars: 1,
                    head_chars: 1,
                    tail_chars: 1,
                    first_line: filler.clone(),
                }
                .to_line()
                .unwrap()
            })
            .collect();
        std::fs::write(&manifest, format!("{}\n", lines.join("\n"))).unwrap();

        let _ = offload_if_large_to(
            dir.path(),
            "call-new",
            "bash",
            "n".repeat(9000),
            OFFLOAD_THRESHOLD,
        )
        .await;

        let contents = std::fs::read_to_string(&manifest).unwrap();
        let entries = spill::parse_manifest(&contents);
        // Pruned to the newest MANIFEST_KEEP_LINES, then the new entry appended.
        assert_eq!(entries.len(), MANIFEST_KEEP_LINES + 1);
        assert_eq!(entries.first().unwrap().call_id, "old-800");
        assert_eq!(entries.last().unwrap().call_id, "call-new");
    }

    #[tokio::test]
    async fn concurrent_prune_and_appends_keep_every_new_record() {
        let dir = TempDir::new().unwrap();
        let manifest = dir
            .path()
            .join(spill::manifest_rel_path("test-session").unwrap());
        std::fs::create_dir_all(manifest.parent().unwrap()).unwrap();
        let filler = "x".repeat(1500);
        let old: Vec<String> = (0..300)
            .map(|i| {
                spill::SpillEntry {
                    version: 1,
                    record_id: format!("old-record-{i}"),
                    session_id: "test-session".into(),
                    run_id: "old-run".into(),
                    call_id: format!("old-{i}"),
                    tool: "bash".into(),
                    path: format!(".lulu/sessions/test-session/tool-cache/old-{i}.txt"),
                    total_chars: 1,
                    head_chars: 1,
                    tail_chars: 1,
                    first_line: filler.clone(),
                }
                .to_line()
                .unwrap()
            })
            .collect();
        std::fs::write(&manifest, format!("{}\n", old.join("\n"))).unwrap();

        // Drive the locked transaction directly with an AMPLE lock budget:
        // this test asserts the no-lost-update invariant (an append that
        // happened is never dropped by a concurrent prune), not the
        // production skip-under-contention policy. With the production 250ms
        // budget a queued writer may deliberately SKIP on a loaded machine
        // (best-effort by design — first seen as a CI-only failure on the
        // starved 2-core runner); that contract is covered separately below.
        let handles: Vec<_> = (0..12)
            .map(|i| {
                let manifest = manifest.clone();
                let filler = filler.clone();
                tokio::task::spawn_blocking(move || {
                    let line = spill::SpillEntry {
                        version: 1,
                        record_id: format!("new-record-{i}"),
                        session_id: "test-session".into(),
                        run_id: "new-run".into(),
                        call_id: format!("concurrent-{i}"),
                        tool: "bash".into(),
                        path: format!(".lulu/sessions/test-session/tool-cache/new-{i}.txt"),
                        total_chars: 1,
                        head_chars: 1,
                        tail_chars: 1,
                        first_line: filler,
                    }
                    .to_line()
                    .unwrap();
                    let options = workspace_fs::LockedJsonlOptions {
                        lock_file_name: "manifest.lock",
                        max_bytes: MANIFEST_MAX_BYTES,
                        tail_read_bytes: MANIFEST_TAIL_READ_BYTES,
                        keep_lines: MANIFEST_KEEP_LINES,
                        lock_timeout: Duration::from_secs(30),
                        retry_interval: MANIFEST_LOCK_RETRY,
                    };
                    let outcome = workspace_fs::append_jsonl_locked(
                        &manifest,
                        &format!("{line}\n"),
                        &options,
                    )
                    .unwrap();
                    assert!(
                        matches!(outcome, workspace_fs::LockedJsonlOutcome::Appended),
                        "ample-budget append must not time out"
                    );
                })
            })
            .collect();
        for handle in handles {
            handle.await.unwrap();
        }

        let entries = spill::parse_manifest(&std::fs::read_to_string(&manifest).unwrap());
        for i in 0..12 {
            let id = format!("concurrent-{i}");
            assert!(
                entries.iter().any(|entry| entry.call_id == id),
                "locked manifest transaction lost {id}"
            );
        }
    }

    /// The full offload path's manifest append is BEST-EFFORT: under lock
    /// contention a writer may skip rather than block a tool result (the
    /// spill file itself is still written). So concurrency here asserts only
    /// the honest contract — whatever landed is intact, nothing is torn —
    /// while the strict no-lost-update invariant is proven above at the
    /// transaction layer with an ample lock budget.
    #[tokio::test]
    async fn concurrent_offloads_append_best_effort_without_corruption() {
        let dir = TempDir::new().unwrap();
        let manifest = dir
            .path()
            .join(spill::manifest_rel_path("test-session").unwrap());
        let workspace = dir.path().to_path_buf();
        let writes = (0..12).map(|i| {
            let workspace = workspace.clone();
            async move {
                let id = format!("concurrent-{i}");
                offload_if_large_to(&workspace, &id, "bash", "n".repeat(9000), OFFLOAD_THRESHOLD)
                    .await;
            }
        });
        futures::future::join_all(writes).await;

        let raw = std::fs::read_to_string(&manifest).unwrap();
        let entries = spill::parse_manifest(&raw);
        let raw_lines = raw.lines().filter(|l| !l.trim().is_empty()).count();
        assert_eq!(entries.len(), raw_lines, "torn or corrupt manifest line");
        let landed = (0..12)
            .filter(|i| {
                let id = format!("concurrent-{i}");
                entries.iter().any(|entry| entry.call_id == id)
            })
            .count();
        assert!(landed >= 1, "no concurrent append landed at all");
    }

    #[tokio::test]
    async fn deliverable_spill_writes_artifact_and_manifest() {
        let dir = TempDir::new().unwrap();
        let answer = format!("# Big report\n{}", "detail ".repeat(2000));
        let view = spill_deliverable_to(dir.path(), &answer, OFFLOAD_THRESHOLD)
            .await
            .unwrap();

        // View is a head+marker+tail pointing at an artifacts file.
        assert!(view.starts_with("# Big report"));
        assert!(view.contains(".lulu/sessions/test-session/artifacts/answer-"));
        assert!(view.chars().count() < answer.chars().count());

        // The artifact holds the full answer.
        let entry = {
            let contents = std::fs::read_to_string(
                dir.path()
                    .join(spill::manifest_rel_path("test-session").unwrap()),
            )
            .unwrap();
            spill::parse_manifest(&contents).pop().unwrap()
        };
        assert_eq!(entry.tool, spill::DELIVERABLE_TOOL);
        assert_eq!(entry.first_line, "# Big report");
        let stored = std::fs::read_to_string(dir.path().join(&entry.path)).unwrap();
        assert_eq!(stored, answer);
    }

    #[tokio::test]
    async fn deliverable_spill_is_content_addressed_and_size_gated() {
        let dir = TempDir::new().unwrap();
        // Under threshold → no spill, no artifact dir.
        assert!(
            spill_deliverable_to(dir.path(), "short answer", OFFLOAD_THRESHOLD)
                .await
                .is_none()
        );
        // Same oversized answer twice → same artifact file, not a duplicate.
        let answer = "again ".repeat(2000);
        let v1 = spill_deliverable_to(dir.path(), &answer, OFFLOAD_THRESHOLD)
            .await
            .unwrap();
        let v2 = spill_deliverable_to(dir.path(), &answer, OFFLOAD_THRESHOLD)
            .await
            .unwrap();
        assert_eq!(v1, v2);
        let artifacts: Vec<_> = std::fs::read_dir(
            dir.path()
                .join(spill::artifacts_subdir("test-session").unwrap()),
        )
        .unwrap()
        .collect();
        assert_eq!(artifacts.len(), 1, "content-addressed name must dedup");
    }

    #[tokio::test]
    async fn spill_path_displays_relative_to_workspace() {
        let dir = TempDir::new().unwrap();
        let huge = "a".repeat(10_000);
        let out = offload_if_large_to(dir.path(), "call-5", "bash", huge, OFFLOAD_THRESHOLD).await;
        // Path in the marker is workspace-relative, not absolute.
        let abs = dir.path().to_string_lossy().to_string();
        assert!(
            !out.contains(&abs),
            "absolute workspace path must not leak into marker"
        );
        assert!(out.contains(".lulu/sessions/test-session/tool-cache/test-run-call-5.txt"));
    }

    #[tokio::test]
    async fn fallback_on_path_with_no_workspace_returns_original() {
        // Use a non-writable path so create_dir_all fails. /dev/null
        // is a regular file on macOS; trying to mkdir under it errors
        // cleanly without breaking anything.
        let huge = "a".repeat(10_000);
        let out = offload_if_large_to(
            Path::new("/dev/null/nope"),
            "call-6",
            "bash",
            huge.clone(),
            OFFLOAD_THRESHOLD,
        )
        .await;
        assert_eq!(out, huge, "filesystem error must return original unchanged");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn symlinked_cache_component_is_rejected() {
        use std::os::unix::fs::symlink;

        let workspace = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        symlink(outside.path(), workspace.path().join(".lulu")).unwrap();
        let input = "x".repeat(OFFLOAD_THRESHOLD + 1);
        let out = offload_if_large_to(
            workspace.path(),
            "call-link-dir",
            "bash",
            input.clone(),
            OFFLOAD_THRESHOLD,
        )
        .await;

        assert_eq!(out, input);
        assert!(!outside.path().join("tool-cache").exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn symlinked_spill_and_manifest_targets_are_not_followed() {
        use std::os::unix::fs::symlink;

        let workspace = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        let cache = workspace
            .path()
            .join(spill::cache_subdir("test-session").unwrap());
        std::fs::create_dir_all(&cache).unwrap();

        let spill_victim = outside.path().join("spill-victim.txt");
        std::fs::write(&spill_victim, "KEEP SPILL").unwrap();
        symlink(
            &spill_victim,
            cache.join(spill_filename("test-run", "call-link-file")),
        )
        .unwrap();
        let input = "x".repeat(OFFLOAD_THRESHOLD + 1);
        let out = offload_if_large_to(
            workspace.path(),
            "call-link-file",
            "bash",
            input.clone(),
            OFFLOAD_THRESHOLD,
        )
        .await;
        assert_eq!(out, input);
        assert_eq!(
            std::fs::read_to_string(&spill_victim).unwrap(),
            "KEEP SPILL"
        );

        let manifest_victim = outside.path().join("manifest-victim.txt");
        let original = "M".repeat(MANIFEST_MAX_BYTES as usize + 1);
        std::fs::write(&manifest_victim, &original).unwrap();
        let session_root = workspace
            .path()
            .join(spill::session_root("test-session").unwrap());
        symlink(&manifest_victim, session_root.join("manifest.jsonl")).unwrap();
        let _ = offload_if_large_to(
            workspace.path(),
            "call-safe",
            "bash",
            "y".repeat(OFFLOAD_THRESHOLD + 1),
            OFFLOAD_THRESHOLD,
        )
        .await;
        assert_eq!(std::fs::read_to_string(&manifest_victim).unwrap(), original);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn symlinked_artifacts_component_is_rejected() {
        use std::os::unix::fs::symlink;

        let workspace = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        let session_root = workspace
            .path()
            .join(spill::session_root("test-session").unwrap());
        std::fs::create_dir_all(&session_root).unwrap();
        symlink(outside.path(), session_root.join("artifacts")).unwrap();
        let answer = "report ".repeat(OFFLOAD_THRESHOLD);

        assert!(
            spill_deliverable_to(workspace.path(), &answer, OFFLOAD_THRESHOLD)
                .await
                .is_none()
        );
        assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn symlinked_manifest_lock_is_not_followed() {
        use std::os::unix::fs::symlink;

        let workspace = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        let session_root = workspace
            .path()
            .join(spill::session_root("test-session").unwrap());
        std::fs::create_dir_all(&session_root).unwrap();
        let victim = outside.path().join("lock-victim.txt");
        std::fs::write(&victim, "KEEP LOCK").unwrap();
        symlink(&victim, session_root.join("manifest.lock")).unwrap();

        let _ = offload_if_large_to(
            workspace.path(),
            "call-lock-link",
            "bash",
            "z".repeat(OFFLOAD_THRESHOLD + 1),
            OFFLOAD_THRESHOLD,
        )
        .await;

        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "KEEP LOCK");
        assert!(!session_root.join("manifest.jsonl").exists());
    }
}
