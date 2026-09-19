use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use std::sync::Arc;

use capabilities_core::{CapabilityContext, OutputVerdict, RequestEdit};
use model::{Message, StopReason, ToolDef, Usage};

use super::lifecycle::catch_hook;
use super::request::{fold_system_suffix, request_messages};
use super::Agent;

impl<D, O> Agent<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    fn return_output_tool(&self) -> ToolDef {
        let schema = schemars::schema_for!(O);
        let params = serde_json::to_value(schema).unwrap_or(serde_json::json!({"type":"object"}));
        ToolDef::new(
            self.finish_tool_name,
            "Return your final structured output. Call this tool to finish the task.",
            params,
        )
    }

    pub(crate) fn all_tool_defs(&self, include_return: bool) -> Vec<ToolDef> {
        let mut defs: Vec<ToolDef> = self.tools.iter().map(|t| t.def.clone()).collect();
        if include_return {
            defs.push(self.return_output_tool());
        }
        defs
    }

    /// The tool schemas shipped with every request (the registered tools),
    /// excluding the synthetic `_return_output` tool that only exists for
    /// structured-output runs. Used by the `/context` report to account for the
    /// per-request tool-schema overhead.
    pub fn tool_defs(&self) -> Vec<ToolDef> {
        self.all_tool_defs(false)
    }

    /// Dry-run request assembly for `history`, returning the `(messages, tools)`
    /// a model request WOULD carry: the base system prompt, the history, the
    /// static tool defs, then every capability's `before_request` applied to a
    /// throwaway working copy (the same hook the real request path fires), with
    /// the system suffix folded in. This is the ONE authoritative assembly path
    /// the `/context` gauge should measure against — callers must not
    /// re-derive it (that copy silently drifts as assembly changes).
    ///
    /// Deliberately omits what shapes only the wire form, not the accounted
    /// context: the per-turn work ledger, proactive tool-result shedding,
    /// request validate/repair, and outgoing redaction. Those are turn-time
    /// concerns; the gauge reports the pre-shed carried size, which is also the
    /// input the compaction auto-threshold wants. `ctx` supplies the hook run
    /// state (session id, window, dry-run flag); build it detached for a
    /// preview.
    pub async fn preview_request(
        &self,
        ctx: &CapabilityContext,
        history: &[Message],
    ) -> (Vec<Message>, Vec<ToolDef>) {
        let mut messages = request_messages(&self.system_prompt, history, &[]);
        let mut tools = self.tool_defs();
        let mut thinking: Option<String> = None;
        let mut system_suffix = String::new();
        {
            let mut edit = RequestEdit {
                messages: &mut messages,
                system_suffix: &mut system_suffix,
                tool_defs: &mut tools,
                thinking: &mut thinking,
            };
            for cap in self.capabilities.iter() {
                catch_hook(
                    cap.before_request(ctx, &mut edit),
                    cap.name(),
                    "before_request (preview)",
                )
                .await;
            }
        }
        if !system_suffix.is_empty() {
            fold_system_suffix(&mut messages, &system_suffix);
        }
        (messages, tools)
    }

    /// Build a per-fire [`CapabilityContext`] for a lifecycle hook from the
    /// run's deps, refreshing the live `step` + `usage`. Returns `None` when no
    /// typed capability adapter was installed (generic/test agents), so
    /// lifecycle hooks fire only for a capability-enabled production agent and
    /// every writable tool without a capability context falls to the fail-safe
    /// deny branch.
    ///
    /// Deliberately does NOT early-return `None` when `self.capabilities` is
    /// empty once the adapter is installed: that used to short-circuit
    /// `before_tool`'s gate loop straight to the no-gate branch
    /// (`gate_ran == false`), which means an empty capability list in
    /// production would silently allow every writable tool with no sandbox or
    /// approval prompt. Permission must be fail-safe, never fail-open: an empty
    /// `self.capabilities` still produces a real `CapabilityContext`, so
    /// `before_tool`'s all-abstained branch (deny writable tools) is reached
    /// instead. `AfterTurnGuard::new` and the `before_tool`/`after_tool` hook
    /// loops already no-op correctly on an empty capability list, so this
    /// changes no other behavior.
    pub(super) fn hook_ctx(
        &self,
        deps: &D,
        step: u32,
        usage: &Usage,
        run_id: &str,
    ) -> Option<CapabilityContext> {
        self.hook_ctx_with_window(
            deps,
            step,
            usage,
            run_id,
            capabilities_core::budget::effective_window(self.model.as_ref()),
        )
    }

    pub(super) fn hook_ctx_with_window(
        &self,
        deps: &D,
        step: u32,
        usage: &Usage,
        run_id: &str,
        context_window: usize,
    ) -> Option<CapabilityContext> {
        let adapter = self.capability_adapter.as_ref()?;
        let mut ctx = (adapter.hook_context)(deps);
        ctx.run_id = Arc::from(run_id);
        ctx.step = step;
        ctx.usage = usage.clone();
        ctx.model_name = Arc::from(self.model.name().to_string());
        ctx.provider = self.model.provider();
        // The handle a capability gets is the redaction pass wrapped around
        // the live client, not the client itself. The agent's own requests are
        // scrubbed in the request cycle; a request a capability builds and
        // sends through this handle never passes that point, so the pass rides
        // on the handle instead — every auxiliary caller is covered without
        // knowing it. Metadata (provider, settings, effort levels) is forwarded,
        // so the wrapped handle answers exactly as the client would.
        ctx.model = Some(Arc::new(capability_redaction::RedactingModel::new(
            self.model.clone(),
        )));
        ctx.context_window = context_window;
        Some(ctx)
    }

    /// Stable conversation identity carried by production capability deps.
    /// Generic test agents use the empty scope.
    pub(super) fn session_id<'a>(&self, deps: &'a D) -> &'a str {
        self.capability_adapter
            .as_ref()
            .map_or("", |adapter| (adapter.session_id)(deps))
    }

    /// Fire `before_finish` over every capability for a terminal answer and
    /// return the first [`OutputVerdict::Retry`] feedback (or `None` to accept).
    /// Threads the generation's `stop` reason onto the context so a
    /// grounding/abstention validator can tell a `MaxTokens`-truncated answer
    /// from a natural stop before trusting it. Shared by BOTH terminal paths —
    /// the free-text path and the structured `_return_output` ladder — so a
    /// capability's finish-time verdict can't silently vanish depending on
    /// whether the run emits free text or a typed output. A panicking validator
    /// falls back to Accept (the turn completes).
    pub(super) async fn run_before_finish(
        &self,
        deps: &D,
        step: u32,
        usage: &Usage,
        stop: Option<StopReason>,
        output: &str,
        run_id: &str,
    ) -> Option<String> {
        let mut ctx = self.hook_ctx(deps, step, usage, run_id)?;
        ctx.stop_reason = stop;
        for cap in self.capabilities.iter() {
            let verdict = catch_hook(cap.before_finish(&ctx, output), cap.name(), "before_finish")
                .await
                .unwrap_or(OutputVerdict::Accept);
            if let OutputVerdict::Retry(msg) = verdict {
                return Some(msg);
            }
        }
        None
    }
}
