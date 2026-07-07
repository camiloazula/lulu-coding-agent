//! Session-context capability — injects live per-turn context into the prompt.
//!
//! Uses the `before_request` lifecycle hook to append a small transient block to
//! *this request's* tail context (never the durable history) with: the current
//! date, working directory, and git branch; the repo's language/ecosystem
//! identity (seeded from `detect_languages`); and the repo's own `LULU.md`
//! project guide. Models otherwise have no idea what day it is, where they're
//! working, or what the project IS; this grounds them each turn without baking
//! stale values into the static system prompt.
//!
//! The project guide is LULU's OWN `LULU.md` — never `CLAUDE.md` (Claude Code's
//! file) or any other tool's: LULU is a distinct assistant and must not adopt a
//! competitor's project-memory convention.
//!
//! `Open` capability (toggleable). Re-evaluated every request, so the values
//! stay current across a long session.

use std::path::Path;
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use async_trait::async_trait;
use capabilities_core::{history, Capability, CapabilityContext, RequestEdit, ToolResponse};
use model::{Message, Part, Role, Tool, ToolDef};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The repo's language/ecosystem identity line, refreshed from
/// `capability_io::project_language_summary` and injected into every request's
/// context. This grounds the agent in *what the project actually is* — Rust,
/// a TS+Python monorepo, etc. — so it can't mistake incidental tooling config
/// (a `.claude/` dir, a Claude-Code README note) for the project's purpose.
static PROJECT_SUMMARY: OnceLock<RwLock<Option<String>>> = OnceLock::new();

fn project_summary_cell() -> &'static RwLock<Option<String>> {
    PROJECT_SUMMARY.get_or_init(|| RwLock::new(None))
}

/// Seed the project-identity summary injected each session. Last write wins so
/// config reloads/workspace changes cannot leave stale project identity behind.
pub fn set_project_summary(summary: String) {
    *project_summary_cell()
        .write()
        .unwrap_or_else(PoisonError::into_inner) = Some(summary);
}

fn project_summary() -> Option<String> {
    project_summary_cell()
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// lulu's OWN project-instructions file. Deliberately NOT `CLAUDE.md` (that's
/// Claude Code's project memory), `.cursorrules`, or any other tool's — lulu is
/// a distinct assistant and must not piggyback on a competitor's convention.
const GUIDE_FILE: &str = "LULU.md";
/// Cap on the guide injected each request, so a long `LULU.md` can't blow a
/// small local model's context. A concise guide stays well under this.
const GUIDE_MAX_BYTES: usize = 4096;
/// Cached workspace-root `LULU.md`, refreshed by [`Capability::configure`].
/// `None` when the repo has no `LULU.md` (the common case — nothing is injected
/// then).
static PROJECT_GUIDE: OnceLock<RwLock<Option<String>>> = OnceLock::new();

fn project_guide_cell() -> &'static RwLock<Option<String>> {
    PROJECT_GUIDE.get_or_init(|| RwLock::new(None))
}

/// The repo's own `LULU.md` (capped), read from the workspace root. lulu's
/// project guide — its purpose + conventions — so the agent grounds "what is
/// this project" in the project's own words rather than inferring it from
/// structure. Returns `None` if absent.
fn project_guide() -> Option<String> {
    project_guide_cell()
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

fn refresh_project_context() {
    *project_summary_cell()
        .write()
        .unwrap_or_else(PoisonError::into_inner) = capability_io::project_language_summary();
    *project_guide_cell()
        .write()
        .unwrap_or_else(PoisonError::into_inner) = read_project_guide();
}

fn read_project_guide() -> Option<String> {
    let dir = capabilities_core::workspace_dirs().into_iter().next()?;
    let raw = std::fs::read_to_string(dir.join(GUIDE_FILE)).ok()?;
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| truncate_guide(trimmed))
}

/// Cap the guide at [`GUIDE_MAX_BYTES`] on a line boundary, appending a marker
/// when it truncates (so the model knows the guide is partial).
fn truncate_guide(s: &str) -> String {
    if s.len() <= GUIDE_MAX_BYTES {
        return s.to_string();
    }
    let mut out = String::new();
    for line in s.lines() {
        if out.len() + line.len() + 1 > GUIDE_MAX_BYTES {
            break;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("… (truncated)");
    out
}

/// The session-context capability.
pub struct SessionContextCapability;

#[async_trait]
impl Capability for SessionContextCapability {
    fn name(&self) -> &'static str {
        "session-context"
    }

    fn description(&self) -> &'static str {
        "Turn context injection."
    }

    fn configure(&self, _cfg: &config::Config) {
        refresh_project_context();
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        vec![history_lookup_tool()]
    }

    async fn before_request(&self, ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        let block = render_context(ctx.context_window, &ctx.session_id).await;
        merge_tail_user_context(edit.messages, &block);
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct HistoryLookupArgs {
    /// Narrow query over this session's execution journal. Use exact forms like
    /// `last_failed_command`, `last_successful_test`, `file crates/foo.rs`, or
    /// `search literal text`.
    query: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
struct HistoryLookupData {
    query: String,
    result: String,
}

fn history_lookup_tool() -> Tool<CapabilityContext> {
    let def = ToolDef::new(
        "history_lookup",
        "Look up exact prior session facts from lulu's execution journal: failed commands, files touched, or literal event text. This is for recovery, not broad semantic search.",
        serde_json::to_value(schemars::schema_for!(HistoryLookupArgs))
            .unwrap_or_else(|_| serde_json::json!({ "type": "object" })),
    );
    Tool::typed(
        def,
        |ctx: CapabilityContext, args: HistoryLookupArgs| async move {
            let Some(workspace) = capabilities_core::workspace_dirs().into_iter().next() else {
                return Ok(ToolResponse::<HistoryLookupData>::error(
                    "no workspace",
                    "history lookup needs an active workspace",
                ));
            };
            let session_id = ctx.session_id.to_string();
            let query = args.query;
            let result_query = query.clone();
            let result = tokio::task::spawn_blocking(move || {
                history::read_events_nofollow(&workspace, &session_id)
                    .map(|events| history::lookup(&events, &result_query))
            })
            .await
            .map_err(|e| format!("history lookup worker failed: {e}"));
            match result {
                Ok(Ok(result)) => Ok(ToolResponse::ok(
                    "history lookup",
                    HistoryLookupData { query, result },
                )),
                Ok(Err(error)) => Ok(ToolResponse::error(
                    "history unavailable",
                    error.to_string(),
                )),
                Err(error) => Err(error),
            }
        },
    )
    .read_only()
}

fn merge_tail_user_context(messages: &mut Vec<Message>, block: &str) {
    if block.trim().is_empty() {
        return;
    }
    let content = format!("Context for this request:\n\n{block}");
    if let Some(last) = messages.last_mut() {
        if last.role == Role::User {
            last.parts.push(Part::Text {
                content: format!("\n\n{content}").into(),
            });
            return;
        }
    }
    messages.push(Message::user(content));
}

/// Render the context block appended near the request tail.
async fn render_context(window_tokens: usize, session_id: &str) -> String {
    let date = chrono::Local::now().format("%Y-%m-%d").to_string();
    let mut lines = vec![
        "# Session context".to_string(),
        format!("- Today's date: {date}"),
    ];
    let workspace = capabilities_core::workspace_dirs().into_iter().next();
    if let Some(dir) = &workspace {
        lines.push(format!("- Working directory: {}", dir.display()));
        if let Some(branch) = git_branch(dir).await {
            lines.push(format!("- Git branch: {branch}"));
        }
    }
    // The project's true identity (languages + ecosystems), so the model never
    // has to infer "what is this" from incidental tooling files.
    if let Some(summary) = project_summary() {
        if !summary.is_empty() {
            lines.push(format!("- Project: {summary}"));
        }
    }
    let mut block = lines.join("\n");
    // lulu's own project guide (LULU.md) — purpose + conventions, in the
    // project's words. Appended as its own section so the model has the
    // authoritative description, not an inference.
    if let Some(guide) = project_guide() {
        block.push_str("\n\n# Project guide (LULU.md)\n");
        block.push_str(&guide);
    }
    // Spilled outputs (the spill manifest): re-surfaced per-request so the
    // pointers survive compaction — the in-history markers get summarized
    // away, but this block is rebuilt from disk on every request.
    if let Some(dir) = &workspace {
        if let Some(spills) = spill_block(dir, window_tokens, session_id).await {
            block.push_str("\n\n");
            block.push_str(&spills);
        }
        if let Some(task_state) = task_state_block(dir, session_id).await {
            block.push_str("\n\n");
            block.push_str(&task_state);
        }
    }
    block
}

async fn task_state_block(workspace: &Path, session_id: &str) -> Option<String> {
    let workspace = workspace.to_path_buf();
    let session_id = session_id.to_string();
    tokio::task::spawn_blocking(move || {
        history::read_events_nofollow(&workspace, &session_id)
            .ok()
            .and_then(|events| {
                let state = history::task_state_from_events(&events);
                history::render_task_state(&state)
            })
    })
    .await
    .ok()
    .flatten()
}

/// Most manifest entries surfaced per request (large-window models).
const SPILL_MAX_ENTRIES: usize = 10;
/// Fewest entries surfaced (tiny-window local models still get the newest few).
const SPILL_MIN_ENTRIES: usize = 3;
/// Window tokens per surfaced entry — the scaling knob between the clamps.
const SPILL_TOKENS_PER_ENTRY: usize = 8192;

/// Render the spill-manifest block: the newest still-existing spill files,
/// newest first, capped by a window-scaled entry count. `None` when there is
/// no manifest or no listed file still exists (nothing is injected then —
/// the common no-spills session pays zero tokens for this feature).
async fn spill_block(workspace: &Path, window_tokens: usize, session_id: &str) -> Option<String> {
    let manifest_workspace = workspace.to_path_buf();
    let manifest_session_id = session_id.to_string();
    let raw = tokio::task::spawn_blocking(move || {
        capabilities_core::spill::read_manifest_nofollow(&manifest_workspace, &manifest_session_id)
    })
    .await
    .ok()?
    .ok()?;
    let limit =
        (window_tokens / SPILL_TOKENS_PER_ENTRY).clamp(SPILL_MIN_ENTRIES, SPILL_MAX_ENTRIES);

    let mut lines = Vec::new();
    // Newest last in the manifest → walk backwards for newest-first.
    for e in capabilities_core::spill::parse_manifest(&raw).iter().rev() {
        if lines.len() >= limit {
            break;
        }
        // The manifest is workspace-controlled input. Accept only the exact
        // relative path shapes produced by the spill writer before opening or
        // elevating any field into the system message.
        if !capabilities_core::spill::is_safe_spill_path_for_session(&e.path, session_id) {
            continue;
        }
        // Defense in depth: the manifest is physically session-scoped, and
        // every entry must also claim the active session.
        if session_id.is_empty() || e.session_id != session_id {
            continue;
        }
        // Skip entries whose spill file was cleaned up — a pointer to a
        // deleted file is worse than no pointer.
        let spill_workspace = workspace.to_path_buf();
        let spill_path = e.path.clone();
        let exists = tokio::task::spawn_blocking(move || {
            capabilities_core::spill::spill_file_len_nofollow(&spill_workspace, &spill_path).is_ok()
        })
        .await
        .unwrap_or(false);
        if !exists {
            continue;
        }
        // Only trusted manifest metadata belongs in the transient context. The
        // preview is derived from arbitrary tool/model output, so replaying it
        // here would elevate untrusted content to system-message priority.
        lines.push(format!("- {} ({} chars)", e.path, e.total_chars));
    }
    if lines.is_empty() {
        return None;
    }
    Some(format!(
        "# Spilled outputs (full content on disk — `read` a path to view it)\n{}",
        lines.join("\n")
    ))
}

/// Best-effort current git branch: read `.git/HEAD` and parse the ref. Returns
/// `None` when there is no repo, a detached HEAD, or `.git` is a worktree file.
///
/// Reads asynchronously and NOT cached (unlike [`project_guide`]): the branch
/// can legitimately change mid-session if the user switches it in another
/// terminal, and `before_request` calls this on every model round-trip within
/// a turn — a blocking `std::fs` read here would stall a tokio worker thread
/// each time, and caching the value would show the model a stale branch name.
async fn git_branch(dir: &Path) -> Option<String> {
    let head = tokio::fs::read_to_string(dir.join(".git").join("HEAD"))
        .await
        .ok()?;
    parse_head(&head)
}

/// Extract a branch name from a `.git/HEAD` body: `ref: refs/heads/<branch>` →
/// `<branch>`. A detached HEAD (a raw SHA) yields `None`.
fn parse_head(head: &str) -> Option<String> {
    head.trim()
        .strip_prefix("ref: refs/heads/")
        .map(str::to_string)
}

/// Build the session-context capability for the registry.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(SessionContextCapability)
}

#[cfg(test)]
mod tests;
