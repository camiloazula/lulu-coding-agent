use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use std::sync::Arc;

use capabilities_core::{CapabilityContext, RequestEdit};
use model::{Message, StopReason, ToolDef, Usage};

use super::capability_set::FinishVeto;
use super::request::{fold_system_suffix, request_messages};
use super::Runner;

impl<D, O> Runner<D, O>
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

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
        let (messages, tools, _) = self.preview_request_parts(ctx, history).await;
        (messages, tools)
    }

    /// [`Self::preview_request`], and the part of its system prompt the
    /// capabilities added to the base prompt (the workspace context and the
    /// skills), so a report can say how much of the system prompt is theirs.
    pub async fn preview_request_parts(
        &self,
        ctx: &CapabilityContext,
        history: &[Message],
    ) -> (Vec<Message>, Vec<ToolDef>, String) {
        let mut messages = request_messages(&self.system_prompt, history, &[]);
        let mut tools = self.tool_defs();
        let mut system_suffix = String::new();
        {
            let mut edit = RequestEdit {
                messages: &mut messages,
                system_suffix: &mut system_suffix,
                tool_defs: &mut tools,
            };
            // Nothing of who added what is kept for a preview.
            let mut added = super::sent::Added::default();
            self.capabilities
                .before_request(ctx, &mut edit, &mut added)
                .await;
        }
        if !system_suffix.is_empty() {
            fold_system_suffix(&mut messages, &system_suffix);
        }
        (messages, tools, system_suffix)
    }

    /// The run id the caller chose on its capability context, if any. A
    /// frontend that may cancel the run picks the id up front so it can
    /// record the cancelled turn under it; an empty id (the default) means
    /// the run makes its own.
    pub(super) fn caller_run_id(&self, deps: &D) -> Option<String> {
        let adapter = self.capability_adapter.as_ref()?;
        let run_id = (adapter.hook_context)(deps).run_id;
        (!run_id.is_empty()).then(|| run_id.to_string())
    }

    /// What the tool of the call named `name` declared for the capabilities'
    /// hooks: what it belongs to, which a session rule is bound to, and the
    /// name it has at home, which a plugin's hook is asked about too.
    pub(super) fn bind_tool(&self, context: &mut CapabilityContext, name: &str) {
        let def = self
            .tools
            .iter()
            .find(|tool| tool.def.name.as_str() == name)
            .map(|tool| &tool.def);
        context.call_owner = def.and_then(|def| def.owner.clone());
        context.call_home = def.and_then(|def| def.home_name.clone());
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
        let adapter = self.capability_adapter.as_ref()?;
        let mut ctx = (adapter.hook_context)(deps);
        ctx.run_id = Arc::from(run_id);
        ctx.step = step;
        ctx.usage = usage.clone();
        ctx.model_name = Arc::from(self.model.name().to_string());
        ctx.provider = self.model.provider().cloned();
        // The handle a capability gets is the redaction pass wrapped around
        // the live client, not the client itself. The agent's own requests are
        // scrubbed in the request cycle; a request a capability builds and
        // sends through this handle never passes that point, so the pass rides
        // on the handle instead — every auxiliary caller is covered without
        // knowing it. Metadata (provider, settings, effort levels) is forwarded,
        // so the wrapped handle answers exactly as the client would.
        ctx.model = Some(Arc::new(redaction::RedactingModel::new(self.model.clone())));
        // The limits as the model reports them now: a window read again or a
        // limit learned mid-session reaches the next hook.
        ctx.limits = self.model.limits();
        ctx.engine_profile = self.model.engine_profile();
        Some(ctx)
    }

    /// The counter that sizes this run's requests: the session's, so what
    /// one turn learned corrects the next, or a fresh one when the run has no
    /// session (a generic runner).
    pub(super) fn request_count_for(
        &self,
        deps: &D,
    ) -> Arc<capabilities_core::budget::RequestCount> {
        self.capability_adapter
            .as_ref()
            .map_or_else(Arc::default, |adapter| {
                capabilities_core::budget::RequestCount::for_session(
                    &(adapter.hook_context)(deps).session_state,
                )
            })
    }

    /// The versions this run's requests are compared with: the session's,
    /// so a turn sends again only what changed since the last one, or a
    /// fresh set when the run has no session (a generic runner).
    pub(super) fn last_sent_for(&self, deps: &D) -> Arc<std::sync::Mutex<super::sent::LastSent>> {
        self.capability_adapter
            .as_ref()
            .map_or_else(Arc::default, |adapter| {
                super::sent::LastSent::for_session(&(adapter.hook_context)(deps).session_state)
            })
    }

    /// Fire `before_finish` over every capability for a terminal answer and
    /// return the first [`OutputVerdict::Retry`] as a [`FinishVeto`] (or `None`
    /// to accept).
    /// Threads the generation's `stop` reason onto the context so a
    /// grounding/abstention validator can tell a `MaxTokens`-truncated answer
    /// from a natural stop before trusting it. Shared by BOTH terminal paths —
    /// the free-text path and the structured `_return_output` ladder — so a
    /// capability's finish-time verdict can't silently vanish depending on
    /// whether the run emits free text or a typed output. A panicking validator
    /// falls back to Accept (the turn completes).
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    pub(super) async fn run_before_finish(
        &self,
        deps: &D,
        step: u32,
        usage: &Usage,
        stop: Option<StopReason>,
        output: &str,
        run_id: &str,
    ) -> Option<FinishVeto> {
        let mut ctx = self.hook_ctx(deps, step, usage, run_id)?;
        ctx.stop_reason = stop;
        self.capabilities.before_finish(&ctx, output).await
    }

    /// Fire `after_finish` over every capability on an accepted text answer,
    /// letting each tidy it in place. Runs only once the stall checks and
    /// every `before_finish` have seen the raw reply. Without capabilities
    /// the answer is left as it is.
    pub(super) async fn run_after_finish(
        &self,
        deps: &D,
        step: u32,
        usage: &Usage,
        answer: &mut String,
        run_id: &str,
    ) {
        if let Some(ctx) = self.hook_ctx(deps, step, usage, run_id) {
            self.capabilities.after_finish(&ctx, answer).await;
        }
    }

    /// Ask every capability whether a call sent to the tool `to` in place of
    /// the tool `from` would miss a tool hook the call as made would meet
    /// ([`Capability::tool_hooks_skip`](capabilities_core::Capability::tool_hooks_skip)).
    /// With no capabilities there is no hook to miss.
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    pub(super) async fn tool_hooks_skip(
        &self,
        deps: &D,
        step: u32,
        usage: &Usage,
        run_id: &str,
        from: &str,
        to: &str,
    ) -> bool {
        match self.hook_ctx(deps, step, usage, run_id) {
            Some(ctx) => self.capabilities.tool_hooks_skip(&ctx, from, to).await,
            None => false,
        }
    }

    /// Fire `finish_note` over every capability on an accepted text answer
    /// (after [`Self::run_after_finish`] has tidied it): the notes to add
    /// under it, in registration order.
    pub(super) async fn run_finish_notes(
        &self,
        deps: &D,
        step: u32,
        usage: &Usage,
        answer: &str,
        run_id: &str,
    ) -> Vec<String> {
        match self.hook_ctx(deps, step, usage, run_id) {
            Some(ctx) => self.capabilities.finish_notes(&ctx, answer).await,
            None => Vec::new(),
        }
    }
}
