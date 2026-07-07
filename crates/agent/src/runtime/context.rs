use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use std::sync::Arc;

use capabilities_core::{CapabilityContext, OutputVerdict};
use model::{StopReason, ToolDef, Usage};

use super::lifecycle::catch_hook;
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

    /// Build a per-fire [`CapabilityContext`] for a lifecycle hook from the
    /// run's deps, refreshing the live `step` + `usage`. Returns `None` only
    /// when the deps are not `CapabilityContext` (test agents over other deps
    /// types), so lifecycle hooks fire only for the production agent and every
    /// writable tool without a capability context falls to the fail-safe deny
    /// branch.
    ///
    /// Deliberately does NOT early-return `None` when `self.capabilities` is
    /// empty: that used to short-circuit `before_tool`'s gate loop straight to
    /// the no-gate branch (`gate_ran == false`), which means an empty
    /// capability list in production — not just a non-`CapabilityContext` test
    /// agent — would silently allow every writable tool with no sandbox, no
    /// approval prompt. Permission must be fail-safe, never fail-open
    /// (CLAUDE.md): an empty `self.capabilities` now still produces a real
    /// `CapabilityContext`, so `before_tool`'s all-abstained branch (deny
    /// writable tools) is reached instead. `AfterTurnGuard::new` and the
    /// `before_tool`/`after_tool` hook loops already no-op correctly on an
    /// empty capability list, so this changes no other behavior.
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
        let any: &dyn std::any::Any = deps;
        let mut ctx = any.downcast_ref::<CapabilityContext>()?.clone();
        ctx.run_id = Arc::from(run_id);
        ctx.step = step;
        ctx.usage = usage.clone();
        ctx.model_name = Arc::from(self.model.name().to_string());
        ctx.context_window = context_window;
        Some(ctx)
    }

    /// Stable conversation identity carried by production capability deps.
    /// Generic test agents use the empty scope.
    pub(super) fn session_id<'a>(&self, deps: &'a D) -> &'a str {
        let any: &dyn std::any::Any = deps;
        any.downcast_ref::<CapabilityContext>()
            .map_or("", |ctx| ctx.session_id.as_ref())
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
