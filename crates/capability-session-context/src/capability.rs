use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{history, Capability, CapabilityContext, RequestEdit, ToolResponse};
use model::{Tool, ToolDef};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::context::{discover_project_context, merge_tail_user_context, render_context};
use crate::state::SessionContextState;

/// The session-context capability.
#[derive(Clone, Default)]
pub struct SessionContextCapability {
    pub(crate) state: Arc<SessionContextState>,
}

#[async_trait]
impl Capability for SessionContextCapability {
    fn name(&self) -> &'static str {
        "session-context"
    }

    fn description(&self) -> &'static str {
        "Turn context injection."
    }

    fn bind_resources(&self, resources: &capabilities_core::CapabilityResources) {
        self.state.bind_resources(resources);
    }

    fn configure(&self, cfg: &config::Config) {
        let code_intelligence = self.state.code_intelligence();
        let workspace_dirs = self.state.bound_workspace_dirs();
        let project = discover_project_context(
            &workspace_dirs,
            code_intelligence,
            capability_profile::profile_from_config(cfg),
        );
        self.state.set_project(project);
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        vec![history_lookup_tool(self.state.clone())]
    }

    async fn before_request(&self, ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        let workspace_dirs = self.state.workspace_dirs_for(ctx);
        let project = self.state.project();
        let block = render_context(
            &workspace_dirs,
            &project,
            ctx.context_window,
            &ctx.session_id,
        )
        .await;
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

fn history_lookup_tool(state: Arc<SessionContextState>) -> Tool<CapabilityContext> {
    let def = ToolDef::new(
        "history_lookup",
        "Look up exact prior session facts from lulu's execution journal: failed commands, files touched, or literal event text. This is for recovery, not broad semantic search.",
        serde_json::to_value(schemars::schema_for!(HistoryLookupArgs))
            .unwrap_or_else(|_| serde_json::json!({ "type": "object" })),
    );
    Tool::typed(
        def,
        move |ctx: CapabilityContext, args: HistoryLookupArgs| {
            let state = state.clone();
            async move {
                let workspace_dirs = state.workspace_dirs_for(&ctx);
                let Some(workspace) = workspace_dirs.first().cloned() else {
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
            }
        },
    )
    .read_only()
}
