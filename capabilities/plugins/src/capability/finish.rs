//! The plugins capability's finish hooks: a plugin's `before_finish` and
//! `after_finish` hooks.

use async_trait::async_trait;
use capabilities_core::plugin_wire::{
    AfterFinishIn, AfterFinishReply, BeforeFinishIn, BeforeFinishReply, HookPoint,
};
use capabilities_core::{CapabilityContext, FinishHooks, OutputVerdict};

use crate::runner::{run_hook, HookOutcome};

use super::tool_hooks::clean_reason;
use super::PluginsCapability;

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
            if let HookOutcome::Reply(reply) =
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
            if let HookOutcome::Reply(reply) =
                run_hook::<AfterFinishReply>(&run, HookPoint::AfterFinish, spec, input).await
            {
                reply.apply(answer);
            }
        }
    }
}
