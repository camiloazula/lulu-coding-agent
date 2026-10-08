//! Per-request recall: the session's spilled outputs and its observed task
//! state, rebuilt from disk before every model request so both survive
//! compaction of the in-history markers.

use std::path::{Path, PathBuf};

use capabilities_core::spill::{self, FreshnessEvaluator, FreshnessStatus};
use capabilities_core::{history, SessionLayout};

/// The recall block for one request: spilled outputs, then task state. `None`
/// when the session has neither (the common short session pays nothing).
pub(crate) async fn recall_block(
    workspace_dirs: &[PathBuf],
    layout: &SessionLayout,
    entries: usize,
) -> Option<String> {
    let workspace = workspace_dirs.first()?;
    let blocks: Vec<String> = [
        spill_block(workspace_dirs, layout, entries).await,
        task_state_block(workspace, layout).await,
    ]
    .into_iter()
    .flatten()
    .collect();
    (!blocks.is_empty()).then(|| blocks.join("\n\n"))
}

/// The observed task state derived from the session's events journal.
pub(crate) async fn task_state_block(workspace: &Path, layout: &SessionLayout) -> Option<String> {
    let workspace = workspace.to_path_buf();
    let layout = layout.clone();
    tokio::task::spawn_blocking(move || {
        history::read_events_nofollow(&workspace, &layout)
            .ok()
            .and_then(|events| {
                let state = history::task_state_from_events(&events, &layout);
                history::render_task_state(&state)
            })
    })
    .await
    .ok()
    .flatten()
}

/// The spill-manifest block: the newest still-existing spill files, newest
/// first, capped by `entries` (`WindowPlan::recall_entries`). `None` when there is no
/// manifest or no listed file still exists.
pub(crate) async fn spill_block(
    workspace_dirs: &[PathBuf],
    layout: &SessionLayout,
    entries: usize,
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
    Some(format!(
        "# Spilled outputs (full content on disk — `read` a path to view it; stale or unknown entries must be revalidated before current claims)\n{}",
        lines.join("\n")
    ))
}
