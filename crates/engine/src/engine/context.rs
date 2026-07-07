use std::sync::Arc;

use capabilities_core::{CapabilityContext as CoreCapabilityContext, RequestEdit};
use model::{Message, ToolDef};

use super::{
    support::{catch_hook, fold_system_suffix},
    Engine,
};

impl Engine {
    /// The context-window size the engine sizes everything against: the active
    /// model's window, which already incorporates the per-model `context_window`
    /// config (set from `/model` settings). Drives the compact threshold, the
    /// `/context` report, and the gauge.
    pub(super) fn context_window(&self) -> usize {
        self.bundle.agent.model().context_window_tokens()
    }

    /// Build the request working copy used by `/context`: system prompt,
    /// durable history, static tool definitions, then every loaded
    /// capability's `before_request` hook on cloned data. This is a dry-run of
    /// the same request-edit pipeline the agent uses before calling the model,
    /// excluding only the not-yet-known next user message and per-turn work
    /// ledger.
    async fn preview_next_request(&self) -> (Vec<Message>, Vec<ToolDef>) {
        let system_prompt = self.bundle.agent.system_prompt();
        let include_system = !system_prompt.is_empty();
        let mut messages = Vec::with_capacity(self.messages.len() + usize::from(include_system));
        if include_system {
            messages.push(Message::system(system_prompt.to_string()));
        }
        messages.extend_from_slice(&self.messages);

        let mut tools = self.bundle.agent.tool_defs();
        let mut thinking = None;
        let mut system_suffix = String::new();
        let mut ctx = CoreCapabilityContext::detached();
        ctx.session_id = Arc::from(self.session_id.as_deref().unwrap_or(""));
        ctx.run_id = Arc::from("context-preview");
        ctx.model_name = Arc::from(self.bundle.agent.model().name().to_string());
        ctx.context_window = self.context_window();
        ctx.usage = model::Usage::default();
        ctx.step = 1;
        ctx.session_state = self.session_state.clone();
        ctx.dry_run = true;

        {
            let mut edit = RequestEdit {
                messages: &mut messages,
                system_suffix: &mut system_suffix,
                tool_defs: &mut tools,
                thinking: &mut thinking,
            };
            for cap in self.bundle.capabilities() {
                catch_hook(
                    cap.before_request(&ctx, &mut edit),
                    cap.name(),
                    "before_request (context preview)",
                )
                .await;
            }
        }

        if !system_suffix.is_empty() {
            fold_system_suffix(&mut messages, &system_suffix);
        }

        (messages, tools)
    }

    /// `/context`-style breakdown of the next request after dry-running the
    /// capability request-edit pipeline.
    pub(super) async fn breakdown(&self) -> crate::context_report::ContextBreakdown {
        let (messages, tools) = self.preview_next_request().await;
        crate::context_report::build_breakdown_from_request(
            &messages,
            &tools,
            self.context_window(),
        )
    }
}
