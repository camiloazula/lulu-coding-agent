//! A turn while it runs: its state (`TurnState`), the messages queued behind
//! it, and the methods on `App` that start and finish it.
//!
//! The streaming blocks, as the rest of the TUI reaches them. What a turn
//! does to its blocks is the SDK's (`agent::turn::Transcript`); these only
//! keep what the TUI draws from in step.

use std::collections::VecDeque;
use std::time::Instant;

use agent::Part;

use crate::app::{App, ApprovalPrompt, Phase};
#[cfg(test)]
use crate::turn::TurnBlock;

/// A composed user message parked in the send queue while a turn streams.
/// Carries its attachments so a drop made mid-stream isn't lost.
pub(crate) struct PendingMsg {
    pub(crate) text: String,
    pub(crate) images: Vec<Part>,
}

/// State that exists only while coordinating a model turn.
pub(crate) struct TurnState {
    pub(crate) is_streaming: bool,
    pub(crate) ctrl_c_armed_at: Option<Instant>,
    pub(crate) pending_user_msgs: VecDeque<PendingMsg>,
    pub(crate) stream_start: Option<Instant>,
    pub(crate) stream_out_tokens: u32,
    pub(crate) context_used_tokens: usize,
    pub(crate) context_window_tokens: usize,
    /// What the turn is doing now, from the last event that says so: the
    /// live line's label and the pending step row (§7). Reset when a turn
    /// starts and ends.
    pub(crate) phase: Phase,
    /// When the live line's word last changed: the light's sweep counts
    /// its frames from here, so a new word starts a fresh sweep (§7).
    pub(crate) phase_at: Instant,
    pub(crate) approval_prompt: Option<ApprovalPrompt>,
    pub(crate) suppress_agent_events_until_session_cleared: bool,
    /// What `enter` on the empty input does: the last turn ended on a problem
    /// with an `enter` key (§9.10). Cleared when the next turn starts.
    pub(crate) redo: Option<crate::keymap::Redo>,
}

impl App {
    /// Mark a turn as actively streaming and reset the per-turn counters.
    pub(crate) fn start_stream(&mut self) {
        self.begin_turn(None);
    }

    /// Begin the turn the person's `text` asks for: it opens the turn with
    /// their message, drawn as the input drew it.
    pub(crate) fn start_turn(&mut self, text: String, verb_len: Option<usize>) {
        self.begin_turn(Some(agent::turn::UserMessage { text, verb_len }));
    }

    fn begin_turn(&mut self, message: Option<agent::turn::UserMessage>) {
        self.conversation.transcript.begin(message);
        self.turn.is_streaming = true;
        // A press armed before the turn means nothing once it runs.
        self.disarm_double_presses();
        // A new turn answers the last one's problem, whatever it was.
        self.turn.redo = None;
        // The request is on its way: the engine reads it first.
        let now = Instant::now();
        self.turn.stream_start = Some(now);
        self.turn.stream_out_tokens = 0;
        self.turn.phase = Phase::Reading;
        self.turn.phase_at = now;
    }

    /// Put the light on the live line's word at rest, half a rest from either
    /// sweep, so a test that reads the word's colours reads them still.
    #[cfg(test)]
    pub(crate) fn rest_the_light(&mut self) {
        let frames = crate::tui::resting_frame(self.turn.phase.label().chars().count());
        let ago = std::time::Duration::from_millis(crate::tui::FRAME_MS * frames as u64);
        if let Some(at) = Instant::now().checked_sub(ago) {
            self.turn.phase_at = at;
        }
    }

    /// Record the active step as started at `at`, as its `ToolStart` would.
    #[cfg(test)]
    pub(crate) fn start_active_tool_at(&mut self, at: Option<Instant>) {
        if let (
            Some(TurnBlock::ToolCall {
                call_id,
                name,
                label,
                args,
                ..
            }),
            Some(at),
        ) = (&self.conversation.transcript.active_block, at)
        {
            let started = agent::turn::Started {
                name: name.clone(),
                label: label.clone(),
                args: args.clone(),
                at,
            };
            let call_id = call_id.clone();
            self.conversation.transcript.live.phase = Phase::Running;
            self.conversation.transcript.live.phase_at = at;
            self.conversation
                .transcript
                .record_started(call_id, started);
            self.turn.phase = Phase::Running;
            self.turn.phase_at = at;
        }
    }

    /// Tear down streaming state when a turn reaches `TurnIdle` or errors.
    pub(crate) fn finish_stream(&mut self) {
        self.conversation.transcript.finish();
        self.turn.is_streaming = false;
        // The `!cmd` runs saved while it ran, after its own rows (§9.18).
        self.print_saved_shell_runs();
        self.turn.phase = Phase::default();
        self.turn.stream_start = None;
    }
}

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
}
