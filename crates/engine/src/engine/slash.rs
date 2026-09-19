//! Headless slash-command execution — the non-TUI sibling of the CLI's
//! interactive dispatch. A frontend without a terminal (e.g. the ACP adapter)
//! lists commands via [`Engine::slash_command_list`] and runs one via
//! [`Engine::run_slash`], which returns display TEXT (or an error) instead of
//! driving `App` panels. The CLI's own dispatch is untouched: interactive
//! commands (model picker, capability toggles, …) stay in the TUI; this path
//! only covers what has a meaningful headless form — the engine's built-in
//! verbs plus every capability's `handle_slash`.

use std::collections::HashSet;
use std::sync::Arc;

use capabilities_core::{
    Capability, CapabilityContext, HistoryMaintenanceTrigger, SlashCmd, SlashCommandSpec,
    SlashOutcome,
};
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

        // Static capability verbs take precedence over runtime-generated ones,
        // matching the TUI's collision rules for per-skill commands.
        for cap in self.bundle.capabilities() {
            for cmd in cap.slash_commands() {
                push_command(&mut out, &mut claimed, SlashCommandSpec::from(cmd));
            }
        }
        for cap in self.bundle.capabilities() {
            for command in cap.dynamic_slash_commands() {
                push_command(&mut out, &mut claimed, command);
            }
        }
        out.sort_by(|left, right| left.name.cmp(&right.name));
        out
    }

    /// Execute a slash command headlessly, returning display text (`Ok`) or an
    /// error message (`Err`). Built-in verbs run against engine state; anything
    /// else is offered to each capability's `handle_slash`.
    pub(super) async fn run_slash(
        &mut self,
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
                .run_history_maintenance(HistoryMaintenanceTrigger::Manual, op_rx, event_tx)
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
            "context" => format_context(&self.breakdown().await),
            "clear" => {
                self.messages.clear();
                self.session_id = None;
                self.session_reservation = None;
                self.reset_capability_session_state().await;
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
                let mut ctx = CapabilityContext::detached();
                ctx.session_id = Arc::from(self.session_id.as_deref().unwrap_or(""));
                ctx.session_state = self.session_state.clone();
                ctx.workspace_dirs = self.bundle.workspace_dirs();

                // A static capability verb wins over every dynamic verb, even
                // if a discovered skill happens to use the same name.
                for cap in self.bundle.capabilities() {
                    if let Some(command) = cap
                        .slash_commands()
                        .iter()
                        .find(|command| command.matches(&verb))
                    {
                        return handle_capability_slash(cap.as_ref(), command.name, arg, &ctx)
                            .await;
                    }
                }

                for cap in self.bundle.capabilities() {
                    if let Some(command) = cap
                        .dynamic_slash_commands()
                        .into_iter()
                        .find(|command| command.matches(&verb))
                    {
                        return handle_capability_slash(cap.as_ref(), &command.name, arg, &ctx)
                            .await;
                    }
                }
                return Err(format!("Unknown command: /{verb}"));
            }
        };
        Ok(SlashOutcome::SysMsg(message))
    }
}

async fn handle_capability_slash(
    capability: &dyn Capability,
    verb: &str,
    arg: &str,
    ctx: &CapabilityContext,
) -> Result<SlashOutcome, String> {
    match capability.handle_slash(verb, arg, ctx).await {
        SlashOutcome::Unhandled => Err(format!(
            "Capability '{}' did not handle /{verb}",
            capability.name()
        )),
        outcome => Ok(outcome),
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
