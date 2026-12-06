//! Per-request recall: the session's spilled outputs and its observed task
//! state, rebuilt from disk before every model request so both survive
//! compaction of the in-history markers. Each block leaves out what the
//! request it is added to already shows (`docs/design/system-prompt.md`,
//! "The tail says nothing the request already says").

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use capabilities_core::spill::{self, FreshnessEvaluator, FreshnessStatus};
use capabilities_core::{history, SessionLayout};
use model::{Message, Part, Role};

/// The heading of the block that lists the session's saved outputs.
const SPILL_HEADER: &str =
    "# Outputs saved to files (`read` a path to see one; one not marked fresh may no longer be true)";

/// What a request already shows that recall would otherwise repeat.
#[derive(Debug, Default, Clone)]
pub(crate) struct Shown {
    /// The run the request belongs to: its own user request is the message
    /// above the tail.
    pub(crate) run_id: String,
    /// The spill paths whose offload markers are in a tool result, or an
    /// answer, of the request.
    pub(crate) spills: BTreeSet<String>,
}

impl Shown {
    /// What `messages` show, for a request of run `run_id`.
    pub(crate) fn of(run_id: &str, messages: &[Message]) -> Self {
        let spills = messages
            .iter()
            .flat_map(|message| {
                message.parts.iter().filter_map(|part| match part {
                    Part::ToolResult { content, .. } => Some(content),
                    Part::Text { content } if message.role == Role::Assistant => Some(content),
                    _ => None,
                })
            })
            .flat_map(|body| spill::offload_marker_paths(body))
            .map(str::to_string)
            .collect();
        Self {
            run_id: run_id.to_string(),
            spills,
        }
    }
}

/// The recall block for one request: spilled outputs, then task state. `None`
/// when the session has neither, or the request already shows all of it (the
/// common short session pays nothing).
pub(crate) async fn recall_block(
    workspace_dirs: &[PathBuf],
    layout: &SessionLayout,
    entries: usize,
    shown: &Shown,
) -> Option<String> {
    let workspace = workspace_dirs.first()?;
    let blocks: Vec<String> = [
        spill_block(workspace_dirs, layout, entries, &shown.spills).await,
        task_state_block(workspace, workspace_dirs, layout, &shown.run_id).await,
    ]
    .into_iter()
    .flatten()
    .collect();
    (!blocks.is_empty()).then(|| blocks.join("\n\n"))
}

/// The observed task state derived from the session's events journal, less
/// the user request when run `run_id` journaled it.
pub(crate) async fn task_state_block(
    workspace: &Path,
    roots: &[PathBuf],
    layout: &SessionLayout,
    run_id: &str,
) -> Option<String> {
    let workspace = workspace.to_path_buf();
    let roots = roots.to_vec();
    let layout = layout.clone();
    let run_id = run_id.to_string();
    tokio::task::spawn_blocking(move || {
        history::read_events_nofollow(&workspace, &layout)
            .ok()
            .and_then(|events| {
                let state = history::task_state_in(&events, &layout, &roots).for_run(&run_id);
                history::render_task_state(&state)
            })
    })
    .await
    .ok()
    .flatten()
}

/// The spill-manifest block: the newest still-existing spill files, newest
/// first, capped by `entries` (`WindowPlan::recall_entries`), less those in
/// `shown` (their markers are in the request). `None` when there is no
/// manifest or no listed file still exists.
pub(crate) async fn spill_block(
    workspace_dirs: &[PathBuf],
    layout: &SessionLayout,
    entries: usize,
    shown: &BTreeSet<String>,
) -> Option<String> {
    let workspace = workspace_dirs.first()?.clone();
    let manifest_layout = layout.clone();
    let raw = tokio::task::spawn_blocking(move || {
        spill::read_manifest_nofollow(&workspace, &manifest_layout)
    })
    .await
    .ok()?
    .ok()?;

    let workspace_dirs = workspace_dirs.to_vec();
    let shown = shown.clone();
    let layout = layout.clone();
    let lines = tokio::task::spawn_blocking(move || {
        let mut lines = Vec::new();
        let mut evaluator = FreshnessEvaluator::new(&workspace_dirs, &layout);
        // Newest last in the manifest → walk backwards for newest-first.
        for entry in spill::parse_manifest(&raw).iter().rev() {
            if lines.len() >= entries {
                break;
            }
            // The manifest is workspace-controlled input. Accept only the
            // exact path shapes the spill writer produces for this session,
            // and only entries that claim this session.
            if !layout.is_spill_path(&entry.path) || entry.session_id != layout.session_id {
                continue;
            }
            // Its marker is in the request: the model has the path already.
            if shown.contains(&entry.path) {
                continue;
            }
            // Skip entries whose spill file was cleaned up.
            if spill::spill_file_len_nofollow(&workspace_dirs[0], &layout, &entry.path).is_err() {
                continue;
            }
            let freshness = match evaluator.evaluate(entry) {
                FreshnessStatus::Fresh => "fresh",
                FreshnessStatus::Stale { .. } => "stale: workspace inputs changed",
                FreshnessStatus::Unknown => "freshness unknown",
                FreshnessStatus::Historical => "historical record",
                FreshnessStatus::External => "external snapshot",
                // Content no longer matches its integrity hash: never surface.
                FreshnessStatus::Corrupt => continue,
            };
            // Only trusted manifest metadata and constant status labels belong
            // in transient context. Never replay previews or dependency paths,
            // both of which are workspace/tool-controlled text.
            lines.push(format!(
                "- {} ({} chars; {freshness})",
                entry.path, entry.total_chars
            ));
        }
        lines
    })
    .await
    .ok()?;
    if lines.is_empty() {
        return None;
    }
    Some(format!("{SPILL_HEADER}\n{}", lines.join("\n")))
}
