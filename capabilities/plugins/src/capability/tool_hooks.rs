//! The plugins capability's tool gates and result hooks: a plugin's
//! `before_tool`, egress and `after_tool` hooks, and how a refusal it gives
//! reads to the model.

use async_trait::async_trait;
use capabilities_core::plugin_wire::{AfterToolIn, AfterToolReply, HookPoint};
use capabilities_core::{CapabilityContext, ToolGate, ToolGates, ToolResultHooks};
use serde_json::Value;

use crate::runner::{run_hook, HookOutcome};

use super::{ObservedHook, PluginsCapability};
#[async_trait]
impl ToolGates for PluginsCapability {
    async fn before_tool(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        read_only: bool,
        args: &mut Value,
    ) -> ToolGate {
        self.gate(HookPoint::BeforeTool, ctx, name, read_only, args)
            .await
    }

    async fn before_tool_egress(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        read_only: bool,
        args: &mut Value,
    ) -> ToolGate {
        self.gate(HookPoint::BeforeToolEgress, ctx, name, read_only, args)
            .await
    }

    /// A plugin hook on a tool point (`before_tool`, `before_tool_egress`,
    /// `after_tool`) whose matcher names `from` and not `to` would be skipped
    /// by a call sent to `to` in its place: a `matcher: "bash"` hook that
    /// guards shell lines does not see the `read` the harness serves a plain
    /// file read with.
    async fn tool_hooks_skip(&self, ctx: &CapabilityContext, from: &str, to: &str) -> bool {
        self.active().iter().any(|active| {
            [
                HookPoint::BeforeTool,
                HookPoint::BeforeToolEgress,
                HookPoint::AfterTool,
            ]
            .into_iter()
            .filter_map(|point| active.spec(point))
            .any(|spec| {
                Self::asked_about(spec, ctx, &active.plugin.name, from)
                    && !Self::asked_about(spec, ctx, &active.plugin.name, to)
            })
        })
    }
}

#[async_trait]
impl ToolResultHooks for PluginsCapability {
    async fn after_tool(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        args: &Value,
        result: &mut String,
    ) {
        for active in self.active().iter() {
            let Some(spec) = active.spec(HookPoint::AfterTool) else {
                continue;
            };
            if !Self::asked_about(spec, ctx, &active.plugin.name, name) {
                continue;
            }
            let input = AfterToolIn {
                common: self.common(active, ctx),
                call_id: ctx.call.id.to_string(),
                name: name.to_owned(),
                args: args.clone(),
                result: result.clone(),
            };
            let run = self.run_context(active, &ctx.session.id);
            if spec.is_async {
                let hook = ObservedHook {
                    point: HookPoint::AfterTool,
                    spec,
                    status: ctx.run.hook_status.as_ref(),
                };
                self.observe(active, hook, &run, input).await;
            } else if let HookOutcome::Reply(reply) = {
                let _word = Self::word(active, HookPoint::AfterTool, ctx.run.hook_status.as_ref());
                run_hook::<AfterToolReply>(&run, HookPoint::AfterTool, spec, input).await
            } {
                reply.apply(result);
            }
        }
    }
}

/// The longest reason a plugin may give the model, in characters.
const MAX_REASON_CHARS: usize = 500;

/// A plugin's reason for a refusal as the model sees it: its control
/// characters (a newline included) become spaces or are dropped, and it is cut
/// at [`MAX_REASON_CHARS`]. A plugin's words are data, not a way to put a
/// screen's worth of text or an escape sequence into the conversation.
pub(crate) fn clean_reason(reason: &str) -> String {
    let plain: String = reason
        .chars()
        .filter_map(|ch| match ch {
            '\n' | '\r' | '\t' => Some(' '),
            ch if ch.is_control() => None,
            ch => Some(ch),
        })
        .collect();
    let plain = plain.trim();
    if plain.chars().count() <= MAX_REASON_CHARS {
        return plain.to_owned();
    }
    let mut cut: String = plain.chars().take(MAX_REASON_CHARS).collect();
    cut.push('…');
    cut
}

/// What a plugin's gate that failed counts as: a refusal that says so and
/// nothing of why (the log has that). A failed gate has not cleared the call.
pub(super) fn gate_failed(plugin: &str, phase: HookPoint) -> ToolGate {
    ToolGate::deny(format!(
        "the {plugin} plugin's {} gate failed and did not clear this call, so it was not run",
        phase.as_str()
    ))
}
