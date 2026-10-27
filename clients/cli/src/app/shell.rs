//! What becomes of a `!cmd` run's output (design spec §9.18): `enter` saves
//! it into the conversation, `esc` leaves it out.
//!
//! The rules (a run that ends between turns is printed at once, one that ends
//! while a turn runs waits in the card, saved runs go with the next message
//! as a text part of their own) are `agent::shell::Runs`, the same in every
//! frontend. What is here is the terminal's: where a printed run goes (the
//! blocks the view prints) and when the turn is over.

use agent::shell::Ended;
use agent::Part;

use super::App;
use crate::turn::TurnBlock;

impl App {
    /// A `!cmd` run ended with `block`. Between turns its row is printed at
    /// once; during a turn it waits in the card. Either way it asks.
    pub(crate) fn shell_run_finished(&mut self, block: TurnBlock) {
        let printed = self.shell.finished(block, self.turn.is_streaming);
        self.print_shell(printed);
    }

    /// A `!cmd` run ended as `ended`: a finished one asks like
    /// [`Self::shell_run_finished`]; one you stopped is printed (during a
    /// turn, when it ends) and asks nothing.
    pub(crate) fn shell_run_ended(&mut self, ended: Ended) {
        match ended {
            // The notice of a background operation shares the run loop's
            // channel; it is no run's end, so it is not counted as one.
            Ended::Finished(block, _) if !matches!(block, TurnBlock::ToolCall { .. }) => {
                self.shell_run_finished(block);
            }
            ended => {
                let printed = self.shell.ended(ended, self.turn.is_streaming);
                self.print_shell(printed);
            }
        }
    }

    /// `esc`: stop the `!cmd` runs going. Each ends as the stopped step,
    /// which comes back through the run's channel like any other end.
    pub(crate) fn stop_shell_runs(&mut self) {
        self.shell.stop();
    }

    /// `enter save`, or a message sent or queued with the card up: every
    /// run asking is saved. One that waited out a turn is printed now if
    /// the turn is over, else when it ends.
    pub(crate) fn save_shell_runs(&mut self) {
        let printed = self.shell.save(self.turn.is_streaming);
        self.print_shell(printed);
    }

    /// `esc skip`: every run asking stays out of the conversation. A
    /// printed one gets a notice saying so; one that waited out a turn
    /// leaves nothing behind.
    pub(crate) fn skip_shell_runs(&mut self) {
        for notice in self.shell.skip() {
            crate::slash::sys_msg(self, notice);
        }
    }

    /// Print the saved runs that waited out a turn: called when the turn
    /// ends, after its own rows.
    pub(crate) fn print_saved_shell_runs(&mut self) {
        let printed = self.shell.print_saved();
        self.print_shell(printed);
    }

    /// The saved runs as parts for the message being sent (a card still up
    /// counts as saved: sending is saving), in the order they ran, each cut
    /// to the tool-output budget of the window. Empties the saved list.
    pub(crate) fn take_shell_parts(&mut self) -> Vec<Part> {
        let budget =
            agent::capabilities_core::spill::offload_budget(self.turn.context_window_tokens);
        let taken = self.shell.take_parts(self.turn.is_streaming, budget);
        self.print_shell(taken.print);
        taken.parts
    }

    fn print_shell(&mut self, blocks: Vec<TurnBlock>) {
        self.conversation.transcript.pending_blocks.extend(blocks);
    }
}

#[cfg(test)]
mod tests;
