//! Headless slash-command execution — the non-TUI sibling of the CLI's
//! interactive dispatch. A frontend without a terminal (e.g. the ACP adapter)
//! lists commands via [`Engine::slash_command_list`] and runs one via
//! [`Engine::run_slash`], which returns display TEXT (or an error) instead of
//! driving `App` panels. The CLI's own dispatch is untouched: interactive
//! commands (model picker, capability toggles, …) stay in the TUI; this path
//! only covers what has a meaningful headless form — the engine's built-in
//! verbs plus every capability verb, routed through the bundle.

use std::collections::HashSet;

use capabilities_core::{HistoryMaintenanceTrigger, SlashCmd, SlashCommandSpec, SlashOutcome};
use tokio::sync::mpsc;

use crate::{context_report::ContextBreakdown, events::EngineEvent, ops::EngineOp};

use super::{support::CompactOutcome, Engine};

/// Engine-owned headless verbs. Kept as one table so
/// [`Engine::slash_command_list`] and [`Engine::run_slash`] can't drift.
const BUILTINS: &[SlashCmd] = &[
    SlashCmd {
        name: "compact",
        desc: "Compact the conversation to free up context",
        aliases: &[],
        input_hint: None,
        starts_model_turn: false,
    },
    SlashCmd {
        name: "context",
        desc: "Show context-window usage",
        aliases: &[],
        input_hint: None,
        starts_model_turn: false,
    },
    SlashCmd {
        name: "clear",
        desc: "Clear the conversation history",
        aliases: &[],
        input_hint: None,
        starts_model_turn: false,
    },
    SlashCmd {
        name: "help",
        desc: "List available commands",
        aliases: &[],
        input_hint: None,
        starts_model_turn: false,
    },
    SlashCmd {
        name: "status",
        desc: "Show workspace, model, and configuration status",
        aliases: &[],
        input_hint: None,
        starts_model_turn: false,
    },
];

impl Engine {
    /// The slash commands a headless frontend can run: the engine built-ins
    /// plus every loaded capability's contributed commands.
    pub(super) fn slash_command_list(&self) -> Vec<SlashCommandSpec> {
        let mut out = Vec::new();
        let mut claimed = HashSet::new();
        for command in BUILTINS {
            push_command(&mut out, &mut claimed, SlashCommandSpec::from(command));
        }

        // The bundle lists capability verbs in routing precedence (static
        // before dynamic, then registration order), so the first claim here
        // is also the capability `run_slash` routes to.
        for command in self.bundle.slash_commands() {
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
        op_rx: &mut mpsc::Receiver<EngineOp>,
        event_tx: &mpsc::Sender<EngineEvent>,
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
                CompactOutcome::Applied { before, after } => {
                    format!("Compacted {before} → {after} messages.")
                }
                CompactOutcome::Unchanged => "Already compact — nothing to do.".to_string(),
                CompactOutcome::Unavailable => {
                    return Err(
                        "Compaction is unavailable (no compaction capability is loaded)."
                            .to_string(),
                    )
                }
                CompactOutcome::Failed { reason } => return Err(reason),
                CompactOutcome::Cancelled | CompactOutcome::Shutdown => {
                    return Err("Compaction was interrupted.".to_string());
                }
            },
            "context" => format_context(&self.breakdown(session_id).await),
            "clear" => {
                // A headless frontend keeps naming the same id after a clear
                // (an editor thread's id is fixed), so clearing must empty
                // what is saved under it: the transcript and the session's
                // workspace state (spills, task journal), or the next turn
                // would reload and recall the pre-clear conversation. Then
                // the session boundary.
                self.forget_session(session_id).await?;
                self.bundle.reset_session().await;
                let _ = event_tx.send(EngineEvent::SessionCleared).await;
                "Conversation history cleared.".to_string()
            }
            "help" => self
                .slash_command_list()
                .into_iter()
                .map(|command| format!("/{} — {}", command.name, command.description))
                .collect::<Vec<_>>()
                .join("\n"),
            "status" => self.status_snapshot().await.to_markdown(),
            _ => {
                let ctx = self.detached_context(session_id, "");
                return self.bundle.handle_slash(&verb, arg, &ctx).await;
            }
        };
        Ok(SlashOutcome::SysMsg(message))
    }
}

impl Engine {
    /// Delete everything session memory holds for `session_id`. Nothing to do
    /// for an empty id or without a memory capability; a session that was
    /// never saved is already empty.
    async fn forget_session(&self, session_id: &str) -> Result<(), String> {
        if session_id.is_empty() {
            return Ok(());
        }
        let Some(memory) = self.bundle.session_memory() else {
            return Ok(());
        };
        memory
            .delete_session(session_id)
            .await
            .map(|_| ())
            .map_err(|error| format!("Could not clear the saved conversation: {error}"))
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

/// Render a [`ContextBreakdown`] as the `/context` text a headless frontend
/// shows in place of the TUI's gauge.
fn format_context(breakdown: &ContextBreakdown) -> String {
    let summary = if breakdown.window_tokens == 0 {
        format!(
            "**Context:** {} tokens used (window unknown)",
            breakdown.used_tokens
        )
    } else {
        let pct = breakdown
            .used_tokens
            .saturating_mul(100)
            .checked_div(breakdown.window_tokens)
            .unwrap_or(0);
        format!(
            "**Context:** {} / {} tokens ({pct}%)",
            breakdown.used_tokens, breakdown.window_tokens
        )
    };
    let mut lines = vec![
        summary,
        String::new(),
        "| Segment | Tokens |".to_string(),
        "| --- | --- |".to_string(),
    ];
    for seg in &breakdown.segments {
        lines.push(format!(
            "| {} | {} |",
            seg.label.replace('|', "\\|"),
            seg.tokens
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_format_names_an_unknown_window_without_fake_percentage() {
        let text = format_context(&ContextBreakdown {
            window_tokens: 0,
            used_tokens: 4_371,
            segments: Vec::new(),
        });

        assert!(text.contains("4371 tokens used (window unknown)"));
        assert!(!text.contains("/ 0 tokens"));
        assert!(!text.contains("(0%)"));
    }
}
