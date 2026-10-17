//! The streaming blocks, as the rest of the TUI reaches them. What a turn
//! does to its blocks is the SDK's (`agent::turn::Transcript`); these only
//! keep what the TUI draws from in step.

use crate::app::App;

impl App {
    /// Finalize the active block (see `Transcript::flush_active`).
    #[cfg(test)]
    pub(crate) fn flush_active(&mut self) {
        self.conversation.transcript.flush_active();
    }

    /// Append `data` to the active text block, or start one.
    #[cfg(test)]
    pub(crate) fn append_text(&mut self, data: &str) {
        self.conversation.transcript.append_text(data);
    }

    /// Append `data` to the active reasoning block, or start one.
    #[cfg(test)]
    pub(crate) fn append_thinking(&mut self, data: &str) {
        self.conversation.transcript.append_thinking(data);
    }

    /// The user denied `call_id`'s call, which stops the turn: its step
    /// settles as denied and the others still running as stopped.
    pub(crate) fn deny_step(&mut self, call_id: &str, unstarted: Option<agent::turn::Unstarted>) {
        self.conversation.transcript.deny(call_id, unstarted);
    }
}
