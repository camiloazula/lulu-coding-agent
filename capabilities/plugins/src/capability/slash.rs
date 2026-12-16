//! The plugins capability's `/plugins` command.

use async_trait::async_trait;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{CapabilityContext, SlashCmd, SlashCommands, SlashOutcome};

use crate::status::{list_table, state_of, PluginState};

use super::PluginsCapability;
/// The command every client lists. Its own forms are the clients' (they write
/// the config and rebuild the agent: `ops::run`); here only the list and a
/// reload answer, which is all a run with no client of its own has.
const PLUGINS_SLASH: [SlashCmd; 1] = [SlashCmd {
    name: "plugins",
    description: "List, switch, trust, remove or reload plugins",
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

    async fn run_slash(&self, verb: &str, arg: &str, _ctx: &CapabilityContext) -> SlashOutcome {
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
