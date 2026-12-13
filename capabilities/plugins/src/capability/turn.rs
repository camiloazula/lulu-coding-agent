//! The plugins capability's turn, request and finish hooks: a plugin's
//! `before_turn`, `after_turn`, `before_request`, `before_finish` and
//! `after_finish` hooks.

use std::sync::atomic::Ordering;

use async_trait::async_trait;
use capabilities_core::plugin_wire::{
    AfterFinishIn, AfterFinishReply, BeforeFinishIn, BeforeFinishReply, BeforeRequestIn,
    BeforeRequestReply, BeforeTurnIn, BeforeTurnReply, HookPoint, SessionSource,
};
use capabilities_core::{
    CapabilityContext, FinishHooks, OutputVerdict, RequestEdit, RequestHooks, TurnAbort, TurnHooks,
};

use crate::runner::{run_hook, Outcome};

use super::tool_hooks::clean_reason;
use super::PluginsCapability;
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
                Outcome::Reply(reply) => reply.into_result().map_err(|reason| {
                    format!("plugin {}: {}", active.plugin.name, clean_reason(&reason))
                })?,
                // A broken hook is a panicking hook: it aborts the turn.
                Outcome::Failed(_) => {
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
            self.observe(
                active,
                HookPoint::AfterTurn,
                spec,
                &run,
                ctx.run.hook_status.as_ref(),
                input,
            )
            .await;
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
            if let Outcome::Reply(reply) =
                run_hook::<BeforeRequestReply>(&run, HookPoint::BeforeRequest, spec, input).await
            {
                reply.apply(edit, &mut taken_off);
            }
        }
    }
}

#[async_trait]
impl FinishHooks for PluginsCapability {
    async fn before_finish(&self, ctx: &CapabilityContext, output: &str) -> OutputVerdict {
        for active in self.active().iter() {
            let Some(spec) = active.spec(HookPoint::BeforeFinish) else {
                continue;
            };
            let input = BeforeFinishIn {
                common: self.common(active, ctx),
                draft: output.to_owned(),
            };
            let run = self.run_context(active, &ctx.session.id);
            let _word = Self::word(
                active,
                HookPoint::BeforeFinish,
                ctx.run.hook_status.as_ref(),
            );
            // A failed hook is `Accept`, the in-tree fail-safe.
            if let Outcome::Reply(reply) =
                run_hook::<BeforeFinishReply>(&run, HookPoint::BeforeFinish, spec, input).await
            {
                if let OutputVerdict::Retry(feedback) = reply.into_verdict() {
                    return OutputVerdict::Retry(clean_reason(&feedback));
                }
            }
        }
        OutputVerdict::Accept
    }

    async fn after_finish(&self, ctx: &CapabilityContext, answer: &mut String) {
        for active in self.active().iter() {
            let Some(spec) = active.spec(HookPoint::AfterFinish) else {
                continue;
            };
            let input = AfterFinishIn {
                common: self.common(active, ctx),
                answer: answer.clone(),
            };
            let run = self.run_context(active, &ctx.session.id);
            let _word = Self::word(active, HookPoint::AfterFinish, ctx.run.hook_status.as_ref());
            if let Outcome::Reply(reply) =
                run_hook::<AfterFinishReply>(&run, HookPoint::AfterFinish, spec, input).await
            {
                reply.apply(answer);
            }
        }
    }
}
