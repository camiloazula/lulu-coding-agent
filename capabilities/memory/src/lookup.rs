//! The `history_lookup` tool: exact facts from the session's events journal.

use std::sync::Arc;

use capabilities_core::{history, model_schema, CapabilityContext, SessionMemory, ToolResponse};
use model::{Tool, ToolDef, ToolDisplay, ToolTarget};
use serde::{Deserialize, Serialize};
use tool_macro::{ToolArgs, ToolResult};

use crate::capability::MemoryInner;

/// The compile-time check `#[tool]` makes for its own arguments and result:
/// this tool is built by hand, so it makes the same check itself. The result is
/// the envelope, whose payload must derive `ToolResult` (the envelope's own
/// bound is blanket).
fn assert_model_metadata<A: capabilities_core::ToolArgs, R: capabilities_core::ToolResult>() {}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct HistoryLookupArgs {
    #[field(
        description = "Narrow query over this session's execution journal. Use exact forms like\n\
                       `last_failed_command`, `last_successful_test`, `file sdk/foo.rs`, or\n\
                       `search literal text`."
    )]
    query: String,
}

#[derive(Debug, Clone, Serialize, ToolResult)]
pub(crate) struct HistoryLookupData {
    #[field(description = "The query that was run.")]
    query: String,
    #[field(description = "The journal facts the query matched, as text.")]
    result: String,
}

pub(crate) fn history_lookup_tool(inner: Arc<MemoryInner>) -> Tool<CapabilityContext> {
    assert_model_metadata::<HistoryLookupArgs, ToolResponse<HistoryLookupData>>();
    let def = ToolDef::new(
        "history_lookup",
        "Look up exact prior session facts from lulu's execution journal: failed commands, files touched, or literal event text. This is for recovery, not broad semantic search.",
        model_schema::<HistoryLookupArgs>(),
    )
    .with_display(ToolDisplay::new("Recall", ToolTarget::Text("{query}")));
    Tool::typed(
        def,
        move |ctx: CapabilityContext, args: HistoryLookupArgs| {
            let inner = inner.clone();
            async move {
                let workspace_dirs = inner.workspace_dirs_for(&ctx);
                let Some(workspace) = workspace_dirs.first().cloned() else {
                    return Ok(ToolResponse::<HistoryLookupData>::error(
                        "no workspace",
                        "history lookup needs an active workspace",
                    ));
                };
                let Some(layout) = inner.handle.layout(&ctx.session_id) else {
                    return Ok(ToolResponse::error(
                        "no session",
                        "history lookup needs an active session",
                    ));
                };
                let query = args.query;
                let result_query = query.clone();
                let result = tokio::task::spawn_blocking(move || {
                    history::read_events_nofollow(&workspace, &layout)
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
            }
        },
    )
    .read_only()
}
