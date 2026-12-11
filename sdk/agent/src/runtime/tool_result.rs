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
    #[expect(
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
        found: Vec<model::RiskFinding>,
        held: Option<crate::Held>,
    ) -> (String, u64) {
        // The call's id rides on the context as the gates had it, so an
        // `after_tool` hook can match a result to the call it came from.
        let context = self
            .hook_ctx(deps, iteration, usage, run_id)
            .map(|mut context| {
                context.tool_call_id = std::sync::Arc::from(call_id);
                self.bind_tool(&mut context, name);
                context
            });
        // Web text is evidence, never instructions (#388): marked after every
        // hook, so no capability can drop the notice, and before the journal,
        // the provenance hash and the spill, so all three hold what the model
        // reads. A `read` that pages the spill of such a result is marked too.
        let external = self.carries_external_content(name);
        let provenance = if let Some(context) = &context {
            self.capabilities
                .after_tool(context, name, args, &mut result)
                .await;
            if external || self.reads_external_spill(context, name, args) {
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
            event.findings = history::journal_findings(scrubbed_findings(found));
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
                held,
            })
            .await;

        // The frontends have the whole result (the event above); the model
        // gets it compact, without the `data` keys the tool declared only
        // they show (`ToolDef::display_only`): a file before and after an
        // edit. The journal line and the provenance above hold the whole
        // result; the spill threshold and the redundant-result guard below
        // see what the model sees, and a spill file keeps the pretty form.
        let result = capabilities_core::model_body(&result, &self.display_only_keys(name));

        let result_hash = normalized_hash(&result);
        let body = if ToolIdentity::parse(name).is_some_and(ToolIdentity::bounds_its_own_result) {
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

    /// Whether `name`'s results are text written outside the session: the
    /// tool declares it (`Tool::external_content`), or it has a canonical web
    /// identity, the floor that covers a host's own `web_search`.
    fn carries_external_content(&self, name: &str) -> bool {
        self.tools
            .iter()
            .find(|tool| tool.def.name.as_str() == name)
            .is_some_and(|tool| tool.external_content)
            || ToolIdentity::parse(name).is_some_and(ToolIdentity::carries_external_content)
    }

    /// The keys of `name`'s result `data` that only a frontend shows
    /// ([`model::ToolDef::display_only`]); none for a tool not registered.
    fn display_only_keys(&self, name: &str) -> Vec<&'static str> {
        self.tools
            .iter()
            .find(|tool| tool.def.name.as_str() == name)
            .map_or_else(Vec::new, |tool| tool.def.display_only.clone())
    }

    /// Whether the `read` call `name(args)` pages a spill that the session's
    /// manifest says a tool with external content wrote. Only the first page
    /// of such a spill holds the notice, so every later page is marked again.
    /// Matched by file name, unique per run and call, so an absolute and a
    /// workspace-relative path find the same entry; a path outside the
    /// session's tool cache is never looked up.
    fn reads_external_spill(
        &self,
        context: &capabilities_core::CapabilityContext,
        name: &str,
        args: &serde_json::Value,
    ) -> bool {
        use capabilities_core::spill;
        use std::path::Path;

        if ToolIdentity::parse(name) != Some(ToolIdentity::Read) {
            return false;
        }
        let Some(path) = args.get("path").and_then(serde_json::Value::as_str) else {
            return false;
        };
        let path = Path::new(path);
        let (Some(layout), Some(workspace), Some(file)) = (
            context.session_layout(),
            context.workspace_dirs.first(),
            path.file_name(),
        ) else {
            return false;
        };
        let cache = layout
            .tool_cache
            .strip_prefix(workspace)
            .unwrap_or(&layout.tool_cache);
        if !path.parent().is_some_and(|parent| parent.ends_with(cache)) {
            return false;
        }
        let Ok(manifest) = spill::read_manifest_nofollow(workspace, &layout) else {
            return false;
        };
        spill::parse_manifest(&manifest).iter().any(|entry| {
            Path::new(&entry.path).file_name() == Some(file)
                && self.carries_external_content(&entry.tool)
        })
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
/// The external-content notice is for the model: a JSON envelope's `notice`
/// is not a rendered field, and a plain-text result is shown without its
/// leading notice line.
fn display_envelope(result: &str) -> String {
    use serde_json::{json, Value};

    let Ok(value) = serde_json::from_str::<Value>(result) else {
        let notice = format!("{}\n\n", capabilities_core::EXTERNAL_CONTENT_NOTICE);
        let shown = result.strip_prefix(notice.as_str()).unwrap_or(result);
        return shown.chars().take(500).collect();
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

/// A refused call's findings for the journal, with the mandatory redaction
/// pass over each text. A finding quotes the call (a URL's path and query, a
/// command's argument), and for a fetch or an MCP call the journal line holds
/// nothing else of the arguments, so a key in them must not reach the disk
/// this way. Scrubbed before the journal cuts the texts, so a cut never
/// leaves half a secret unrecognised.
fn scrubbed_findings(mut findings: Vec<model::RiskFinding>) -> Vec<model::RiskFinding> {
    for finding in &mut findings {
        redaction::scrub_text(&mut finding.reason);
        if let Some(target) = &mut finding.target {
            redaction::scrub_text(target);
        }
        if let Some(instead) = &mut finding.instead {
            redaction::scrub_text(instead);
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::display_envelope;
    use capabilities_core::{mark_external_content, EXTERNAL_CONTENT_NOTICE};

    /// The notice is for the model: neither shape of a marked web result shows
    /// it in the TUI, ACP or one-shot display (#388).
    #[test]
    fn the_display_never_shows_the_notice() {
        for raw in [
            r#"{"code":"ok","summary":"1 result(s)","data":{"results":[]}}"#,
            "plain page text",
        ] {
            let mut marked = raw.to_string();
            mark_external_content(&mut marked);
            assert!(marked.contains(EXTERNAL_CONTENT_NOTICE));
            let shown = display_envelope(&marked);
            assert!(!shown.contains(EXTERNAL_CONTENT_NOTICE), "{shown}");
            assert_eq!(shown, display_envelope(raw), "the display is unchanged");
        }
    }
}
