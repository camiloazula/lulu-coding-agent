use std::hash::{Hash, Hasher};

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;

use capabilities_core::{history, ToolIdentity};
use model::Usage;

use super::lifecycle::append_history_event;
use super::{RunEvent, Runner};

impl<D, O> Runner<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    /// Apply post-tool hooks, journal and emit the display envelope, then
    /// enforce the history offload policy. The returned hash always describes
    /// the raw pre-offload result.
    #[allow(
        clippy::too_many_arguments,
        reason = "finalization receives the explicit context for one tool result"
    )]
    pub(super) async fn finalize_tool_result(
        &self,
        deps: &D,
        iteration: u32,
        usage: &Usage,
        call_id: &str,
        name: &str,
        args: &serde_json::Value,
        mut result: String,
        tx: &mpsc::Sender<RunEvent<O>>,
        run_id: &str,
        freshness_basis: capabilities_core::spill::FreshnessBasis,
    ) -> (String, u64) {
        let context = self.hook_ctx(deps, iteration, usage, run_id);
        // Web text is evidence, never instructions (#388): marked after every
        // hook, so no capability can drop the notice, and before the journal,
        // the provenance hash and the spill, so all three hold what the model
        // reads.
        let external =
            ToolIdentity::parse(name).is_some_and(ToolIdentity::carries_external_content);
        let provenance = if let Some(context) = &context {
            self.capabilities
                .after_tool(context, name, args, &mut result)
                .await;
            if external {
                capabilities_core::mark_external_content(&mut result);
            }
            let after = match &freshness_basis {
                capabilities_core::spill::FreshnessBasis::Dependencies { .. } => {
                    crate::tool_offload::capture_tool_basis_in(&context.workspace_dirs, name, args)
                        .await
                }
                other => other.clone(),
            };
            let provenance = capabilities_core::spill::finish_provenance(
                freshness_basis,
                after,
                Some(args),
                &result,
            );
            let mut event = history::tool_event_from_result(
                &context.session_id,
                &context.run_id,
                context.step,
                name,
                args,
                &result,
            );
            event.provenance = Some(provenance.clone());
            append_history_event(context, event).await;
            provenance
        } else {
            if external {
                capabilities_core::mark_external_content(&mut result);
            }
            capabilities_core::spill::finish_provenance(
                freshness_basis,
                capabilities_core::spill::FreshnessBasis::Unknown,
                Some(args),
                &result,
            )
        };

        tracing::Span::current().record("tool.result_size_bytes", result.len());
        if let Some(body) = super::tool_calls::span_payload(&result) {
            tracing::Span::current().record("tool.result", body.as_str());
        }
        let _ = tx
            .send(RunEvent::ToolEnd {
                call_id: call_id.to_string(),
                result: display_envelope(&result),
            })
            .await;

        let result_hash = normalized_hash(&result);
        let body = if ToolIdentity::parse(name) == Some(ToolIdentity::Read) {
            result
        } else {
            let threshold =
                capabilities_core::budget::effective_plan(self.model.as_ref()).offload_chars;
            let workspace_dirs = context
                .as_ref()
                .map_or_else(Vec::new, |context| context.workspace_dirs.to_vec());
            let layout = context
                .as_ref()
                .and_then(capabilities_core::CapabilityContext::session_layout);
            crate::tool_offload::offload_if_large_in(
                crate::tool_offload::ToolOffloadRequest {
                    workspace_dirs: &workspace_dirs,
                    call_id,
                    tool: name,
                    args,
                    threshold,
                    layout: layout.as_ref(),
                    run_id,
                    provenance,
                },
                result,
            )
            .await
        };
        (body, result_hash)
    }
}

fn normalized_hash(result: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    result
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .hash(&mut hasher);
    hasher.finish()
}

/// Reduce a tool-result envelope to the fields rendered by the UI. External
/// plain-text results retain the established bounded fallback.
fn display_envelope(result: &str) -> String {
    use serde_json::{json, Value};

    let Ok(value) = serde_json::from_str::<Value>(result) else {
        return result.chars().take(500).collect();
    };
    let mut display = serde_json::Map::new();
    for field in ["code", "summary", "error", "data"] {
        if let Some(value) = value.get(field).cloned() {
            display.insert(field.to_string(), value);
        }
    }
    if display.is_empty() {
        return result.chars().take(500).collect();
    }
    serde_json::to_string(&Value::Object(display)).unwrap_or_else(|_| json!({}).to_string())
}
