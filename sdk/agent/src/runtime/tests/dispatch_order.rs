//! Pins the dispatch policy of [`CapabilitySet`]: the order capabilities
//! receive each hook, how verdicts combine, and how session boundaries fan
//! out. Registration order is the only order; these tests are what make
//! that a contract rather than an accident.

use super::*;
use crate::runtime::capability_set::{GateCall, GateOutcome, ShutdownBoundary};
use capabilities_core::{
    FinishHooks, Hooks, RequestHooks, SessionSource, SlashCmd, SlashCommandSpec, SlashOutcome,
    StatusRow, ToolGates, ToolResultHooks, TurnAbort, TurnHooks,
};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::time::Duration;

mod boundaries;
mod context;
mod gate_args;
mod gates;
mod hook_context;
mod hook_traits;
mod hooks;
mod slash;
mod slash_panics;
mod status_live;

pub(super) type Log = Arc<HookMutex<Vec<String>>>;

/// A capability named by `tag` that logs `"{tag}:{hook}"` for every turn hook
/// and appends `[tag]` to the request's system suffix.
pub(super) struct OrderCap {
    tag: &'static str,
    log: Log,
}

impl OrderCap {
    pub(super) fn arc(tag: &'static str, log: &Log) -> Arc<dyn Capability> {
        Arc::new(Self {
            tag,
            log: log.clone(),
        })
    }
    fn push(&self, hook: &str) {
        self.log
            .lock()
            .expect("log lock")
            .push(format!("{}:{hook}", self.tag));
    }
}

#[async_trait::async_trait]
impl Capability for OrderCap {
    fn name(&self) -> &str {
        self.tag
    }
    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            turn: Some(self),
            request: Some(self),
            gates: Some(self),
            results: Some(self),
            finish: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl FinishHooks for OrderCap {
    async fn before_finish(&self, _ctx: &CapabilityContext, _output: &str) -> OutputVerdict {
        self.push("before_finish");
        OutputVerdict::Accept
    }
    async fn after_finish(&self, _ctx: &CapabilityContext, answer: &mut String) {
        self.push("after_finish");
        answer.push_str(" [");
        answer.push_str(self.tag);
        answer.push(']');
    }
    async fn finish_note(&self, _ctx: &CapabilityContext, answer: &str) -> Option<String> {
        self.push("finish_note");
        Some(format!("{} saw {answer}", self.tag))
    }
}

#[async_trait::async_trait]
impl ToolResultHooks for OrderCap {
    async fn after_tool(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _args: &serde_json::Value,
        _result: &mut String,
    ) {
        self.push("after_tool");
    }
}

#[async_trait::async_trait]
impl ToolGates for OrderCap {
    async fn before_tool(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        self.push("before_tool");
        ToolGate::Proceed
    }
}

#[async_trait::async_trait]
impl RequestHooks for OrderCap {
    async fn before_request(&self, _ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        self.push("before_request");
        if !edit.system_suffix.is_empty() {
            edit.system_suffix.push(' ');
        }
        edit.system_suffix.push('[');
        edit.system_suffix.push_str(self.tag);
        edit.system_suffix.push(']');
    }
}

#[async_trait::async_trait]
impl TurnHooks for OrderCap {
    async fn before_turn(&self, _ctx: &CapabilityContext) -> Result<(), TurnAbort> {
        self.push("before_turn");
        Ok(())
    }
    async fn after_turn(&self, _ctx: &CapabilityContext) {
        self.push("after_turn");
    }
}

/// A gate capability with a fixed answer per phase that counts its calls.
struct PhaseCap {
    pure: ToolGate,
    interactive: ToolGate,
    egress: ToolGate,
    calls: Arc<AtomicUsize>,
}

impl PhaseCap {
    fn arc(
        pure: ToolGate,
        interactive: ToolGate,
        egress: ToolGate,
    ) -> (Arc<dyn Capability>, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let cap = Arc::new(Self {
            pure,
            interactive,
            egress,
            calls: calls.clone(),
        });
        (cap, calls)
    }
    fn answer(&self, gate: &ToolGate) -> ToolGate {
        self.calls.fetch_add(1, HookOrdering::SeqCst);
        gate.clone()
    }
}

#[async_trait::async_trait]
impl Capability for PhaseCap {
    fn name(&self) -> &'static str {
        "phase"
    }
    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            gates: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl ToolGates for PhaseCap {
    async fn before_tool(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        self.answer(&self.pure)
    }
    async fn before_tool_interactive(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        self.answer(&self.interactive)
    }
    async fn before_tool_egress(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        self.answer(&self.egress)
    }
}

async fn gate(set: &CapabilitySet, read_only: bool) -> GateOutcome {
    set.gate(
        &CapabilityContext::detached(),
        "do_it",
        read_only,
        &mut serde_json::json!({}),
    )
    .await
}

static X_COMMANDS: &[SlashCmd] = &[SlashCmd {
    name: "x",
    desc: "static x",
    aliases: &["ex"],
    input_hint: None,
    starts_model_turn: false,
}];
