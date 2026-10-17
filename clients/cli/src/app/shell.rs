//! What becomes of a `!cmd` run's output (design spec §9.18): `enter` saves
//! it into the conversation, `esc` leaves it out.
//!
//! A run that ends between turns is printed at once; one that ends while a
//! turn runs waits in the shell card, so it never lands between the agent's
//! own steps, and a saved one is printed when the turn ends. Saved runs go
//! with the next message sent, as a text part of their own after its words:
//! nothing is appended to the conversation by itself, and `@` mentions in
//! their output are never expanded.

use agent::Part;
use serde_json::Value;

use super::App;
use crate::turn::{ToolStatus, TurnBlock};

/// One finished `!cmd` run.
#[derive(Clone, Debug)]
pub(crate) struct ShellRun {
    /// Its step row, as `!cmd` draws it (§9.6).
    pub(crate) block: TurnBlock,
    /// It ended while a turn ran: the tree may have been half-edited, so
    /// the model is told its output is a snapshot.
    pub(crate) during_turn: bool,
    /// Its row is in scrollback already.
    pub(crate) printed: bool,
}

impl ShellRun {
    /// The command, as typed after the `!`.
    pub(crate) fn command(&self) -> &str {
        match &self.block {
            TurnBlock::ToolCall { args, .. } => args
                .get("value")
                .and_then(Value::as_str)
                .unwrap_or_default(),
            _ => "",
        }
    }

    /// Whether it failed (a non-zero exit, a timeout, a spawn error).
    pub(crate) fn failed(&self) -> bool {
        matches!(
            &self.block,
            TurnBlock::ToolCall {
                status: ToolStatus::Error,
                ..
            }
        )
    }

    /// What it printed, or why it failed: the words its row shows.
    pub(crate) fn output(&self) -> String {
        let TurnBlock::ToolCall {
            result: Some(result),
            ..
        } = &self.block
        else {
            return String::new();
        };
        serde_json::from_str::<Value>(result)
            .ok()
            .and_then(|envelope| {
                envelope
                    .get("error")
                    .or_else(|| envelope.get("summary"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_default()
    }

    /// What the model reads of it, its output cut to `budget` characters
    /// (the tool-output budget of the window): the head and the tail kept,
    /// as an oversized tool result keeps them.
    pub(crate) fn for_model(&self, budget: usize) -> String {
        let when = if self.during_turn {
            "while you were working on the last turn, so it may show files as they were then"
        } else {
            "before this message"
        };
        let outcome = if self.failed() {
            "it failed"
        } else {
            "it succeeded"
        };
        format!(
            "The user ran a shell command {when}; {outcome}.\n$ {}\n```text\n{}\n```",
            self.command(),
            clamp(&self.output(), budget),
        )
    }
}

/// `text` within `budget` characters: its head and tail, and how much was
/// cut between them. Text that fits is kept whole.
fn clamp(text: &str, budget: usize) -> String {
    let total = text.chars().count();
    if total <= budget {
        return text.to_string();
    }
    let head = budget * 2 / 3;
    let tail = budget - head;
    let start: String = text.chars().take(head).collect();
    let end: String = text.chars().skip(total - tail).collect();
    format!(
        "{start}\n[… {} characters cut …]\n{end}",
        total - head - tail
    )
}

/// The runs waiting on a choice and the ones saved for the next message.
#[derive(Clone, Debug, Default)]
pub(crate) struct ShellRuns {
    /// Finished, no choice made yet: the shell card shows them.
    pub(crate) asking: Vec<ShellRun>,
    /// Saved, in the order they ran, to go with the next message.
    pub(crate) saved: Vec<ShellRun>,
}

impl ShellRuns {
    /// Whether the shell card is up.
    pub(crate) fn is_asking(&self) -> bool {
        !self.asking.is_empty()
    }
}

/// The notice for a run skipped after its row was printed (§9.9): what
/// `skip` did, in full.
pub(crate) fn skipped(command: &str) -> String {
    format!("!{command} skipped, not saved into the conversation")
}

impl App {
    /// A `!cmd` run ended with `block`. Between turns its row is printed at
    /// once; during a turn it waits in the card. Either way it asks.
    pub(crate) fn shell_run_finished(&mut self, block: TurnBlock) {
        let during_turn = self.turn.is_streaming;
        if !during_turn {
            self.conversation
                .transcript
                .pending_blocks
                .push(block.clone());
        }
        self.shell.asking.push(ShellRun {
            block,
            during_turn,
            printed: !during_turn,
        });
    }

    /// `enter save`, or a message sent or queued with the card up: every
    /// run asking is saved. One that waited out a turn is printed now if
    /// the turn is over, else when it ends.
    pub(crate) fn save_shell_runs(&mut self) {
        let asking = std::mem::take(&mut self.shell.asking);
        self.shell.saved.extend(asking);
        if !self.turn.is_streaming {
            self.print_saved_shell_runs();
        }
    }

    /// `esc skip`: every run asking stays out of the conversation. A
    /// printed one gets a notice saying so; one that waited out a turn
    /// leaves nothing behind.
    pub(crate) fn skip_shell_runs(&mut self) {
        for run in std::mem::take(&mut self.shell.asking) {
            if run.printed {
                crate::slash::sys_msg(self, skipped(run.command()));
            }
        }
    }

    /// Print the saved runs that waited out a turn: called when the turn
    /// ends, after its own rows.
    pub(crate) fn print_saved_shell_runs(&mut self) {
        for run in &mut self.shell.saved {
            if !run.printed {
                run.printed = true;
                self.conversation
                    .transcript
                    .pending_blocks
                    .push(run.block.clone());
            }
        }
    }

    /// The saved runs as parts for the message being sent (a card still up
    /// counts as saved: sending is saving), in the order they ran, each cut
    /// to the tool-output budget of the window. Empties the saved list.
    pub(crate) fn take_shell_parts(&mut self) -> Vec<Part> {
        self.save_shell_runs();
        let budget =
            agent::capabilities_core::spill::offload_budget(self.turn.context_window_tokens);
        std::mem::take(&mut self.shell.saved)
            .iter()
            .map(|run| Part::Text {
                content: run.for_model(budget).into(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
