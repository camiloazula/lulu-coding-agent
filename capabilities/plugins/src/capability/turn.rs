//! The plugins capability's turn and request hooks: a plugin's
//! `before_turn`, `after_turn` and `before_request` hooks.

use std::sync::atomic::Ordering;

use async_trait::async_trait;
use capabilities_core::plugin_wire::{
    BeforeRequestIn, BeforeRequestReply, BeforeTurnIn, BeforeTurnReply, HookPoint, SessionSource,
};
use capabilities_core::{CapabilityContext, RequestEdit, RequestHooks, TurnAbort, TurnHooks};

use crate::runner::{run_hook, HookOutcome};

use super::tool_hooks::clean_reason;
use super::{ObservedHook, PluginsCapability};
#[async_trait]
impl TurnHooks for PluginsCapability {
    async fn before_turn(&self, ctx: &CapabilityContext) -> Result<(), TurnAbort> {
        // Each pinned project plugin's folder is looked at once this turn, at
        // its first hook: a change made mid-turn counts from the next turn.
        self.next_turn();
        // A capability a rebuild created after the session began has not been
        // told it: its plugins' `session_start` runs before their first turn.
        if !self.state.started.swap(true, Ordering::SeqCst) {
            self.session_start(SessionSource::New).await;
        }
        for active in self.active().iter() {
            let Some(spec) = active.spec(HookPoint::BeforeTurn) else {
                continue;
            };
            let input = BeforeTurnIn {
                common: self.common(active, ctx),
            };
            let run = self.run_context(active, &ctx.session.id);
            let _word = Self::word(active, HookPoint::BeforeTurn, ctx.run.hook_status.as_ref());
            match run_hook::<BeforeTurnReply>(&run, HookPoint::BeforeTurn, spec, input).await {
                HookOutcome::Reply(reply) => {
                    if let Some(reason) = reply.abort_reason() {
                        return Err(format!(
                            "plugin {}: {}",
                            active.plugin.name,
                            clean_reason(&reason)
                        )
                        .into());
                    }
                }
                // A broken hook is a panicking hook: it aborts the turn.
                HookOutcome::Failed(_) => {
                    return Err(format!(
                        "the {} plugin's before_turn hook failed",
                        active.plugin.name
                    )
                    .into());
                }
            }
        }
        Ok(())
    }

    async fn after_turn(&self, ctx: &CapabilityContext) {
        for active in self.active().iter() {
            let Some(spec) = active.spec(HookPoint::AfterTurn) else {
                continue;
            };
            let input = capabilities_core::plugin_wire::AfterTurnIn {
                common: self.common(active, ctx),
            };
            let run = self.run_context(active, &ctx.session.id);
            let hook = ObservedHook {
                point: HookPoint::AfterTurn,
                spec,
                status: ctx.run.hook_status.as_ref(),
            };
            self.observe(active, hook, &run, input).await;
        }
    }
}

#[async_trait]
impl RequestHooks for PluginsCapability {
    async fn before_request(&self, ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        // The tools the plugins dropped from this request, for `add_tools`.
        let mut taken_off = Vec::new();
        for active in self.active().iter() {
            let Some(spec) = active.spec(HookPoint::BeforeRequest) else {
                continue;
            };
            let input = BeforeRequestIn::from_edit(self.common(active, ctx), ctx.run.dry_run, edit);
            let run = self.run_context(active, &ctx.session.id);
            let _word = Self::word(
                active,
                HookPoint::BeforeRequest,
                ctx.run.hook_status.as_ref(),
            );
            if let HookOutcome::Reply(reply) =
                run_hook::<BeforeRequestReply>(&run, HookPoint::BeforeRequest, spec, input).await
            {
                reply.apply(edit, &mut taken_off);
            }
        }
    }
}
