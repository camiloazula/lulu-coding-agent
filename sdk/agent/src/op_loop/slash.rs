//! Headless slash-command execution — the non-TUI sibling of the CLI's
//! interactive dispatch. A frontend without a terminal (e.g. the ACP adapter)
//! lists commands via [`Agent::slash_command_list`] and runs one via
//! [`Agent::run_slash`], which returns display TEXT (or an error) instead of
//! driving `App` panels. The CLI's own dispatch is untouched: interactive
//! commands (model picker, capability toggles, …) stay in the TUI; this path
//! only covers what has a meaningful headless form — the agent's built-in
//! verbs plus every capability verb, routed through the bundle.

use super::recorder::EventOut;
use std::collections::HashSet;

use capabilities_core::plugin_wire::SessionSource;
use capabilities_core::{HistoryMaintenanceTrigger, SlashCmd, SlashCommandSpec, SlashOutcome};
use tokio::sync::mpsc;

use super::{events::AgentEvent, ops::AgentOp};
use crate::commands::Builtin;

use super::{
    interruption::{CompactionEnd, Interrupted},
    Agent,
};

/// A headless verb that is a row of the builtin table: its words come from
/// [`Builtin`], so the headless list and every frontend's say the same.
const fn builtin_row(builtin: Builtin) -> SlashCmd {
    SlashCmd {
        name: builtin.name(),
        description: builtin.description(),
        aliases: builtin.aliases(),
        input_hint: builtin.usage(),
        starts_model_turn: false,
    }
}

/// Agent-owned headless verbs. Kept as one table so
/// [`Agent::slash_command_list`] and [`Agent::run_slash`] can't drift.
const BUILTINS: &[SlashCmd] = &[
    builtin_row(Builtin::Compact),
    builtin_row(Builtin::Context),
    builtin_row(Builtin::Clear),
    // The headless command list, for a host with no table of its own. The
    // table makes `/help` an alias of `/keys`, which ACP answers itself, so
    // an editor never lists this row.
    SlashCmd {
        name: "help",
        description: "List available commands",
        aliases: &[],
        input_hint: None,
        starts_model_turn: false,
    },
    builtin_row(Builtin::Status),
];

impl Agent {
    /// The slash commands a headless frontend can run in `session_id`: the
    /// agent built-ins plus every loaded capability's contributed commands
    /// (see [`crate::AgentBundle::slash_commands`]).
    pub(super) fn slash_command_list(&self, session_id: &str) -> Vec<SlashCommandSpec> {
        let mut out = Vec::new();
        let mut claimed = HashSet::new();
        for command in BUILTINS {
            push_command(&mut out, &mut claimed, SlashCommandSpec::from(command));
        }

        // The bundle lists capability verbs in routing precedence (static
        // before dynamic, then registration order), so the first claim here
        // is also the capability `run_slash` routes to.
        for command in self.bundle.slash_commands(session_id) {
            push_command(&mut out, &mut claimed, command);
        }
        out.sort_by(|left, right| left.name.cmp(&right.name));
        out
    }

    /// Execute a slash command headlessly in `session_id`, returning display
    /// text (`Ok`) or an error message (`Err`). Built-in verbs run against
    /// that session; anything else goes to its one owning capability through
    /// the bundle, with the session's context.
    pub(super) async fn run_slash(
        &mut self,
        session_id: &str,
        verb: &str,
        arg: &str,
        op_rx: &mut mpsc::Receiver<AgentOp>,
        event_tx: &impl EventOut,
    ) -> Result<SlashOutcome, String> {
        let verb = verb.trim().trim_start_matches('/').to_lowercase();
        let canonical = BUILTINS
            .iter()
            .find(|command| command.matches(&verb))
            .map_or(verb.as_str(), |command| command.name);
        let message = match canonical {
            "compact" => match self
                .run_history_maintenance(
                    session_id,
                    HistoryMaintenanceTrigger::Manual,
                    op_rx,
                    event_tx,
                )
                .await
            {
                Ok(CompactionEnd::Applied { before, after }) => {
                    crate::present::compacted(before, after)
                }
                Ok(CompactionEnd::Unchanged) => "Already compact — nothing to do.".to_string(),
                Ok(CompactionEnd::Unavailable) => {
                    return Err(
                        "Compaction is unavailable (no compaction capability is loaded)."
                            .to_string(),
                    )
                }
                Ok(CompactionEnd::Failed { reason }) => return Err(reason),
                Err(Interrupted::Cancelled | Interrupted::Shutdown) => {
                    return Err("Compaction was interrupted.".to_string());
                }
            },
            "context" => self
                .bundle
                .context_breakdown(session_id)
                .await
                .to_markdown(),
            "clear" => {
                // A headless frontend keeps naming the same id after a clear
                // (an editor thread's id is fixed), so clearing must empty
                // what is saved under it: the transcript and the session's
                // workspace state (spills, task journal), or the next turn
                // would reload and recall the pre-clear conversation. Then
                // that session's boundary; other sessions keep their state.
                self.bundle
                    .clear_session(session_id)
                    .await
                    .map_err(|error| error.to_string())?;
                self.bundle
                    .reset_session_of(session_id, SessionSource::New)
                    .await;
                let _ = event_tx
                    .send(AgentEvent::SessionReset {
                        session_id: session_id.to_string(),
                    })
                    .await;
                let _ = event_tx.send(AgentEvent::SessionCleared).await;
                "Conversation history cleared.".to_string()
            }
            "help" => self
                .slash_command_list(session_id)
                .into_iter()
                .map(|command| format!("/{} — {}", command.name, command.description))
                .collect::<Vec<_>>()
                .join("\n"),
            "status" => self.bundle.status_report(session_id).await.to_markdown(),
            _ => {
                let ctx = self.bundle.detached_context(session_id, "");
                return self.bundle.run_slash(&verb, arg, &ctx).await;
            }
        };
        Ok(SlashOutcome::SysMsg(message))
    }

    /// `AgentOp::Slash`: `run_slash`, answering the op's `reply`.
    pub(super) async fn slash_op(
        &mut self,
        op: AgentOp,
        op_rx: &mut mpsc::Receiver<AgentOp>,
        event_tx: &impl EventOut,
    ) {
        // The op loop sends only a `Slash` here.
        let AgentOp::Slash {
            session_id,
            verb,
            arg,
            reply,
        } = op
        else {
            debug_assert!(false, "slash_op takes only a `Slash` op");
            return;
        };
        let result = self
            .run_slash(&session_id, &verb, &arg, op_rx, event_tx)
            .await;
        let _ = reply.send(result);
    }
}

fn push_command(
    commands: &mut Vec<SlashCommandSpec>,
    claimed: &mut HashSet<String>,
    mut command: SlashCommandSpec,
) {
    let canonical = command.name.to_ascii_lowercase();
    if command.name.is_empty() || claimed.contains(&canonical) {
        return;
    }
    claimed.insert(canonical);
    command.aliases.retain(|alias| {
        let alias = alias.to_ascii_lowercase();
        !alias.is_empty() && claimed.insert(alias)
    });
    commands.push(command);
}
