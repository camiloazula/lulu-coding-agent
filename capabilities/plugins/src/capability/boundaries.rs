//! The plugins capability's `/plugins` command and its session boundaries:
//! a plugin's `session_start` and `session_end` hooks.

use std::sync::atomic::Ordering;

use async_trait::async_trait;
use capabilities_core::plugin_wire::{
    AckReply, HookPoint, SessionEndIn, SessionEndReason, SessionSource,
};
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{CapabilityContext, Lifecycle, SlashCmd, SlashCommands, SlashOutcome};

use crate::runner::{run_hook, AsyncStart};
use crate::status::{list_table, state_of, PluginState};

use super::PluginsCapability;
/// The command every client lists. Its own forms are the clients' (they write
/// the config and rebuild the agent: `ops::run`); here only the list and a
/// reload answer, which is all a run with no client of its own has.
const PLUGINS_SLASH: [SlashCmd; 1] = [SlashCmd {
    name: "plugins",
    desc: "List, switch, trust, remove or reload plugins",
    aliases: &[],
    input_hint: Some("text | reload | on | off | trust | untrust | remove <name>"),
    starts_model_turn: false,
}];

/// What `/plugins` says where it is not a client's own command (a one-shot
/// run): the forms that change a plugin need a client to write the config.
const ELSEWHERE: &str = "Usage: /plugins [text | reload]. To turn a plugin on or off, trust \
     or remove one, use /plugins in lulu's terminal, app or editor session.";

#[async_trait]
impl SlashCommands for PluginsCapability {
    fn slash_commands(&self) -> &[SlashCmd] {
        &PLUGINS_SLASH
    }

    async fn handle_slash(&self, verb: &str, arg: &str, _ctx: &CapabilityContext) -> SlashOutcome {
        if verb != "plugins" {
            return SlashOutcome::Unhandled;
        }
        match crate::ops::parse(arg) {
            crate::ops::Command::Open(filter) => {
                let off = self.state.off.read().recover_poisoned();
                let pins = self.state.pins.read().recover_poisoned();
                SlashOutcome::SysMsg(list_table(&self.found_now(), &off, &pins, &filter))
            }
            crate::ops::Command::Reload => {
                // The switches and pins last configured, on the folders as
                // they are now. A client that writes the config rebuilds the
                // agent instead (`ops::run`).
                let (off, pins) = (
                    self.state.off.read().recover_poisoned().clone(),
                    self.state.pins.read().recover_poisoned().clone(),
                );
                self.scan(off.clone(), pins.clone());
                let found = self.found_now();
                let on = found
                    .iter()
                    .filter(|entry| state_of(entry, &off, &pins) == PluginState::On)
                    .count();
                SlashOutcome::SysMsg(format!("Reloaded plugins: {} found, {on} on.", found.len()))
            }
            _ => SlashOutcome::SysMsg(ELSEWHERE.to_owned()),
        }
    }
}

#[async_trait]
impl Lifecycle for PluginsCapability {
    async fn reset_session(&self, source: SessionSource) {
        self.state.started.store(true, Ordering::SeqCst);
        self.next_turn();
        self.session_start(source).await;
    }

    /// Close the door on `async` hooks, kill the ones that run, then run
    /// every plugin's `session_end` once, an `async` one waited for up to its
    /// timeout and then killed. Called again, it only kills again.
    async fn shutdown(&self, reason: SessionEndReason) {
        let first = !self.state.closed.swap(true, Ordering::SeqCst);
        self.state.egress.shutdown().await;
        let active = self.active();
        for entry in active.iter() {
            entry.processes.kill_all().await;
        }
        if !first {
            return;
        }
        let cwd = self.workspace_cwd();
        for entry in active.iter() {
            let Some(spec) = entry.spec(HookPoint::SessionEnd) else {
                continue;
            };
            let input = SessionEndIn {
                protocol: capabilities_core::plugin_wire::Protocol,
                plugin: entry.plugin.name.clone(),
                cwd: cwd.clone(),
                reason,
            };
            let run = self.run_context(entry, "");
            if spec.is_async {
                // The event that closes the session: started after the kill
                // above, its reply unread. Nothing outlives lulu, so it is
                // waited for up to its timeout, and then its group is killed;
                // the dispatcher's deadline, cancelling this, kills it too.
                if let AsyncStart::Started = entry.processes.start_for(
                    &run,
                    HookPoint::SessionEnd,
                    spec,
                    input,
                    spec.timeout,
                ) {
                    entry.processes.wait_all().await;
                }
            } else {
                let _ = run_hook::<AckReply>(&run, HookPoint::SessionEnd, spec, input).await;
            }
        }
    }
}
