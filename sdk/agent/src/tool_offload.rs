//! Tool-output offloading: spill oversized tool results to disk so the
//! agent's working context doesn't get swamped during a multi-step
//! investigation.
//!
//! When a tool returns more than [`OFFLOAD_THRESHOLD`] chars, we:
//!
//! 1. Write the full output into the session's tool cache, a JSON body
//!    pretty-printed so `read` can page it by line (the
//!    [`SessionLayout`] the memory capability hands out; with the file backend
//!    `{workspace}/.lulu/sessions/{session_id}/tool-cache/{run}-{call}.txt`).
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
//! Within-turn relief, primarily — across turns, the agent's
//! `truncate_stale_assistant_chrome` already replaces stale tool-result
//! bodies with placeholders. This module addresses the case the
//! cross-turn stripping leaves alone: many tool calls inside a single
//! deep turn (e.g. an "explain this project" investigation).

use std::path::{Path, PathBuf};

pub use capabilities_core::spill::{
    deliverable_offload_budget, new_run_id, offload_budget, HEAD_CHARS, OFFLOAD_THRESHOLD,
    TAIL_CHARS,
};
use capabilities_core::{spill, workspace_fs, SessionLayout};
use tracing::warn;

/// Capture dependency fingerprints off the async worker before a tool runs.
/// The post-execution capture happens only when the result actually spills.
pub async fn capture_tool_basis_in(
    workspace_dirs: &[PathBuf],
    tool: &str,
    args: &serde_json::Value,
) -> spill::FreshnessBasis {
    let workspace_dirs = workspace_dirs.to_vec();
    let tool = tool.to_string();
    let args = args.clone();
    tokio::task::spawn_blocking(move || spill::capture_tool_basis(&workspace_dirs, &tool, &args))
        .await
        .unwrap_or(spill::FreshnessBasis::Unknown)
}

/// Classify assistant deliverables as historical until exact evidence lineage
/// is available for generated answers.
pub fn capture_deliverable_basis_in(workspace_dirs: &[PathBuf]) -> spill::FreshnessBasis {
    spill::capture_deliverable_basis(workspace_dirs)
}

/// Generation and storage context for one potentially oversized tool result.
pub struct ToolOffloadRequest<'a> {
    pub workspace_dirs: &'a [PathBuf],
    pub call_id: &'a str,
    pub tool: &'a str,
    pub args: &'a serde_json::Value,
    pub threshold: usize,
    /// Where the owning session keeps its spills. `None` (no session, or no
    /// memory capability loaded) means nothing is offloaded.
    pub layout: Option<&'a SessionLayout>,
    pub run_id: &'a str,
    pub provenance: spill::SpillProvenance,
}

/// Offload `result` if it exceeds the request's threshold.
///
/// On success returns a `head + marker + tail` view of the original, with a
/// path the model can re-read. On any filesystem error the original result is
/// returned unchanged. The result moves through the common no-spill path
/// without a byte-for-byte copy.
pub async fn offload_if_large_in(request: ToolOffloadRequest<'_>, result: String) -> String {
    let Some(workspace) = request.workspace_dirs.first().cloned() else {
        // No sandbox capability registered yet → no workspace root we
        // can write to safely. Skip offloading.
        return result;
    };
    offload_if_large_to_for_run_with_basis(request, &workspace, result).await
}

/// The session layout the test-facing helpers write under.
#[cfg(test)]
fn test_layout(session_id: &str) -> SessionLayout {
    SessionLayout::under(Path::new(".lulu/sessions"), session_id).expect("valid test session id")
}

/// Same policy as [`offload_if_large_in`] with one explicit workspace root,
/// under the `test-session` layout.
#[cfg(test)]
pub(crate) async fn offload_if_large_to(
    workspace: &Path,
    call_id: &str,
    tool: &str,
    result: String,
    threshold: usize,
) -> String {
    let workspace_dirs = vec![workspace.to_path_buf()];
    let args = serde_json::Value::Null;
    let before = capture_tool_basis_in(&workspace_dirs, tool, &args).await;
    let provenance = spill::finish_provenance(before.clone(), before, Some(&args), &result);
    offload_if_large_to_for_run_with_basis(
        ToolOffloadRequest {
            workspace_dirs: &workspace_dirs,
            call_id,
            tool,
            args: &args,
            threshold,
            layout: Some(&test_layout("test-session")),
            run_id: "test-run",
            provenance,
        },
        workspace,
        result,
    )
    .await
}

#[cfg(test)]
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
async fn offload_if_large_to_for_run(
    workspace: &Path,
    call_id: &str,
    tool: &str,
    result: String,
    threshold: usize,
    session_id: &str,
    run_id: &str,
) -> String {
    let workspace_dirs = vec![workspace.to_path_buf()];
    let args = serde_json::Value::Null;
    let before = capture_tool_basis_in(&workspace_dirs, tool, &args).await;
    let provenance = spill::finish_provenance(before.clone(), before, Some(&args), &result);
    offload_if_large_to_for_run_with_basis(
        ToolOffloadRequest {
            workspace_dirs: &workspace_dirs,
            call_id,
            tool,
            args: &args,
            threshold,
            layout: Some(&test_layout(session_id)),
            run_id,
            provenance,
        },
        workspace,
        result,
    )
    .await
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn offload_if_large_to_for_run_with_basis(
    request: ToolOffloadRequest<'_>,
    workspace: &Path,
    result: String,
) -> String {
    if result.chars().count() <= request.threshold {
        return result;
    }

    let Some(layout) = request.layout else {
        warn!("no session layout for this run; offloading skipped");
        return result;
    };
    // The model's body is compact JSON, one line; the file keeps it pretty,
    // so `read` can page it by line range, and the view the model gets is
    // the file's own head and tail (what the manifest records as seen).
    // A spill that cannot be written returns `result` as it came.
    let body = capabilities_core::spill_body(&result);
    // The manifest's hash is of the file as it is written. The provenance
    // came with the hash of the result as the tool returned it, which is not
    // what the file holds (compact, then written as lines): left as it was,
    // every spill would read as tampered with and the recall would drop it.
    let mut provenance = request.provenance;
    provenance.content_sha256 = spill::content_sha256(&body);
    let cache_dir = match workspace_fs::ensure_dir_nofollow_async(
        workspace,
        &layout.tool_cache,
        "spill",
    )
    .await
    {
        Ok(dir) => dir,
        Err(e) => {
            warn!(error = %e, path = %layout.tool_cache.display(), "unsafe tool-cache path; offloading skipped");
            return result;
        }
    };
    // tokio::fs runs the syscalls on the blocking pool, so the spill write can't
    // occupy the async worker running the run loop (the run loop is already
    // async here). Best-effort: any error returns the original result unchanged.
    // Provider call IDs commonly restart at values such as `call_1` in a new
    // turn or session. Include the unique run identity so persisted manifest
    // entries can never be silently retargeted by a later spill.
    let spill_path: PathBuf = cache_dir.join(spill_filename(request.run_id, request.call_id));

    if let Err(e) =
        workspace_fs::write_file_nofollow_async(&spill_path, body.as_bytes().to_vec(), "spill")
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

    // Record the spill in the manifest so it stays indexed on disk even after
    // compaction summarizes the in-history marker away (grounding checks
    // answers against it; the memory capability recalls it every request).
    // Best-effort, like the spill itself.
    spill::record_spill(
        workspace,
        layout,
        spill::SpillRecord {
            run_id: request.run_id,
            call_id: request.call_id,
            tool: request.tool,
            path: &display_path,
            content: &body,
            excerpt_threshold: request.threshold,
            provenance: Some(provenance),
        },
    )
    .await;

    build_partial_view(&body, &display_path, request.threshold)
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
pub struct DeliverableOffloadRequest<'a> {
    pub workspace_dirs: &'a [PathBuf],
    pub text: &'a str,
    pub threshold: usize,
    /// Where the owning session keeps its artifacts.
    pub layout: &'a SessionLayout,
    pub run_id: &'a str,
    pub basis: spill::FreshnessBasis,
    pub derived_from: Vec<String>,
}

pub async fn spill_deliverable_in(request: DeliverableOffloadRequest<'_>) -> Option<String> {
    let workspace = request.workspace_dirs.first().cloned()?;
    spill_deliverable_to_for_run(request, &workspace).await
}

/// Same policy as [`spill_deliverable_in`] with one explicit workspace root,
/// under the `test-session` layout.
#[cfg(test)]
pub(crate) async fn spill_deliverable_to(
    workspace: &Path,
    text: &str,
    threshold: usize,
) -> Option<String> {
    let workspace_dirs = vec![workspace.to_path_buf()];
    let basis = capture_deliverable_basis_in(&workspace_dirs);
    let layout = test_layout("test-session");
    spill_deliverable_to_for_run(
        DeliverableOffloadRequest {
            workspace_dirs: &workspace_dirs,
            text,
            threshold,
            layout: &layout,
            run_id: "test-run",
            basis,
            derived_from: Vec::new(),
        },
        workspace,
    )
    .await
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn spill_deliverable_to_for_run(
    request: DeliverableOffloadRequest<'_>,
    workspace: &Path,
) -> Option<String> {
    if request.text.chars().count() <= request.threshold {
        return None;
    }

    let artifacts = &request.layout.artifacts;
    let dir = match workspace_fs::ensure_dir_nofollow_async(workspace, artifacts, "spill").await {
        Ok(dir) => dir,
        Err(e) => {
            warn!(error = %e, path = %artifacts.display(), "unsafe artifacts path; spill skipped");
            return None;
        }
    };

    let stem = format!("answer-{}", spill::content_sha256(request.text));
    let path = dir.join(format!("{stem}.md"));
    if let Err(e) =
        workspace_fs::write_file_nofollow_async(&path, request.text.as_bytes().to_vec(), "spill")
            .await
    {
        warn!(error = %e, path = %path.display(), "artifact write failed; spill skipped");
        return None;
    }

    let display_path = path
        .strip_prefix(workspace)
        .map_or_else(|_| path.display().to_string(), |p| p.display().to_string());
    let provenance = spill::finish_provenance_with_lineage(
        request.basis.clone(),
        request.basis,
        None,
        request.text,
        request.derived_from,
    );
    spill::record_spill(
        workspace,
        request.layout,
        spill::SpillRecord {
            run_id: request.run_id,
            call_id: &stem,
            tool: spill::DELIVERABLE_TOOL,
            path: &display_path,
            content: request.text,
            excerpt_threshold: request.threshold,
            provenance: Some(provenance),
        },
    )
    .await;

    Some(build_truncated_view(
        request.text,
        &display_path,
        request.threshold,
    ))
}

/// Build the head + marker + tail view. Pure string work — extracted
/// so tests can exercise it without filesystem. Head/tail are derived from the
/// active `threshold` (half / quarter), so a smaller window keeps proportionally
/// less verbatim.
fn build_truncated_view(result: &str, display_path: &str, threshold: usize) -> String {
    let (head, tail, omitted) = excerpt_of(result, threshold);
    // The marker is the shared `capabilities_core::spill` format — the budget
    // shedder parses it back out to keep the spill path when stubbing.
    let marker = spill::offload_marker(omitted, display_path);
    format!("{head}\n\n{marker}\n\n{tail}")
}

/// The kept head, the kept tail and the count of chars left out between them.
fn excerpt_of(result: &str, threshold: usize) -> (String, String, usize) {
    let head_chars = threshold / 2;
    let tail_chars = threshold / 4;
    let total = result.chars().count();
    let head: String = result.chars().take(head_chars).collect();
    let tail_start = total.saturating_sub(tail_chars);
    let tail: String = result.chars().skip(tail_start).collect();
    let omitted = total.saturating_sub(head_chars).saturating_sub(tail_chars);
    (head, tail, omitted)
}

/// What a cut envelope says in `next`, where every `truncated` result names
/// how to get the rest.
const PARTIAL_NEXT: &str = "  \"next\": \"only the head and the tail of this result are kept and the middle is cut out (see the note below): `read` the file it names for the rest\",\n";

/// The head + marker + tail view of a tool result's spill body, told as what it
/// is: part of the result.
///
/// The system prompt says `ok` means `data` is the whole result, and a flag
/// such as `"truncated": false` says the same. A head and a tail of a result
/// are not that, so the excerpt the model reads says `truncated` (with a
/// `next` that names the remedy, as every capped result does) and a `data`
/// flag that says nothing was cut says that something was. The spill file keeps
/// the result as the tool made it, whole, so only the view changes; the head
/// is still the file's first characters and the tail its last, which is what
/// the manifest records as seen. A body that is not an envelope (a plain-text
/// tool's) says nothing about being whole and is cut as it is.
fn build_partial_view(body: &str, display_path: &str, threshold: usize) -> String {
    if !body.starts_with("{\n  \"code\"") {
        return build_truncated_view(body, display_path, threshold);
    }
    let (head, tail, omitted) = excerpt_of(body, threshold);
    // The lifted texts under their headings are the tool's own words, never
    // an envelope key, so only the JSON before the first heading is marked.
    let json_chars = body
        .find("\n\n--- ")
        .map_or(body.chars().count(), |at| body[..at].chars().count());
    let total = body.chars().count();
    let tail_start = total.saturating_sub(threshold / 4);
    // An envelope that has its own `next` keeps it: a second key of the same
    // name would be read as the last, and the tool's own words lost.
    let has_next = body
        .lines()
        .take_while(|line| !line.starts_with("--- "))
        .any(|line| line.starts_with("  \"next\":"));
    let head = mark_partial_json(&head, json_chars, has_next);
    let tail = mark_partial_json(&tail, json_chars.saturating_sub(tail_start), has_next);
    let marker = spill::offload_marker(omitted, display_path);
    format!("{head}\n\n{marker}\n\n{tail}")
}

/// `excerpt` with its first `json_chars` characters (the envelope's JSON, not
/// the texts lifted under headings after it) marked as partial: a top-level
/// `"code": "ok"` becomes `truncated` with its `next` (unless the envelope
/// has one: `has_next`), and a `"truncated": false` key of the envelope or of
/// its `data` becomes `true`. A flag of a nested value (a list's entry, a
/// child object) is that value's own and stays. Pretty-printed JSON puts each
/// key on a line of its own, indented by its depth, and a string value cannot
/// hold a bare line break, so a key is matched by its line and its indent.
fn mark_partial_json(excerpt: &str, json_chars: usize, has_next: bool) -> String {
    let split = excerpt
        .char_indices()
        .nth(json_chars)
        .map_or(excerpt.len(), |(at, _)| at);
    let (json, rest) = excerpt.split_at(split);
    let mut out = String::with_capacity(excerpt.len() + PARTIAL_NEXT.len());
    for line in json.split_inclusive('\n') {
        let key = line.trim_end_matches('\n');
        if key == "  \"code\": \"ok\"," {
            out.push_str("  \"code\": \"truncated\",\n");
            if !has_next {
                out.push_str(PARTIAL_NEXT);
            }
        } else if matches!(
            key,
            "  \"truncated\": false"
                | "  \"truncated\": false,"
                | "    \"truncated\": false"
                | "    \"truncated\": false,"
        ) {
            out.push_str(&line.replacen("false", "true", 1));
        } else {
            out.push_str(line);
        }
    }
    out.push_str(rest);
    out
}

/// Make a `call_id` safe to use as a filename. Tool-call ids from
/// providers are usually short alphanumeric / hyphenated strings, but
/// we defensively strip anything unusual. Filename never includes
/// path separators, leading dots, or whitespace.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
mod tests;
