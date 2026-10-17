//! What a consumer that cannot take a block back may send, and when.
//!
//! A frontend that shows text as it streams can redraw it when a capability
//! rejects the draft ([`Transcript::reject_draft`]). One that sends it over a
//! wire (ACP, one-shot's stdout) cannot, so it holds the answer until it
//! knows what the text is: [`Transcript::take_final`] hands over only the
//! blocks no rejection can reach any more, and [`Transcript::release`] the
//! rest once the segment ends (a call starts, the run ends).

use super::{Block, Transcript};

impl Transcript {
    /// Whether answer text that is more than whitespace is held: settled and
    /// waiting, or still streaming. A rejection may take it back.
    #[must_use]
    pub fn holds_text(&self) -> bool {
        let text = |block: &Block| matches!(block, Block::Text { text } if !text.trim().is_empty());
        self.pending_blocks.iter().any(text) || self.active_block.as_ref().is_some_and(text)
    }

    /// Everything settled, the block streaming now included: the segment has
    /// ended, so none of it can be rejected any more.
    pub fn release(&mut self) -> Vec<Block> {
        // A step still running is not a block to send: it settles with its end.
        if !self
            .active_block
            .as_ref()
            .is_some_and(Block::is_running_step)
        {
            self.flush_active();
        }
        self.take_pending()
    }

    /// The settled blocks that no rejection can reach: those before the first
    /// answer text of the run still open (a draft takes that text back, with
    /// whatever sits behind it). When the run is closed (a call is running, or
    /// the turn is over) that is all of them.
    pub fn take_final(&mut self) -> Vec<Block> {
        let closed = self
            .active_block
            .as_ref()
            .is_some_and(Block::is_running_step)
            || !self.running_steps.is_empty()
            || !self.live.streaming;
        if closed {
            return self.take_pending();
        }
        // A whole-reply rejection passes over the row of an earlier part, so
        // that row does not end the run.
        let run_start = self
            .pending_blocks
            .iter()
            .rposition(|block| block.ends_run(true))
            .map_or(0, |at| at + 1);
        let first_text = self.pending_blocks[run_start..]
            .iter()
            .position(|block| matches!(block, Block::Text { text } if !text.trim().is_empty()))
            .map_or(self.pending_blocks.len(), |at| run_start + at);
        self.pending_blocks.drain(..first_text).collect()
    }

    /// The settled steps, taken out of the queue wherever they sit: a step
    /// never waits behind text, because no rejection takes a step back.
    pub fn take_steps(&mut self) -> Vec<Block> {
        let mut steps = Vec::new();
        let mut rest = Vec::with_capacity(self.pending_blocks.len());
        for block in std::mem::take(&mut self.pending_blocks) {
            if matches!(block, Block::ToolCall { .. }) {
                steps.push(block);
            } else {
                rest.push(block);
            }
        }
        self.pending_blocks = rest;
        steps
    }
}

/// Take the unfinished turn's narration out of `blocks`: the answer text that
/// precedes a [`Block::Incomplete`] (since the last block that is none of
/// text, a thought or a notice) was the model saying what it would do, never
/// the answer, a reply continued after a cut included. Returns it joined; the
/// blocks keep everything else, in order.
pub fn take_narration(blocks: &mut Vec<Block>) -> String {
    let mut narration = String::new();
    let mut at = 0;
    while at < blocks.len() {
        if !matches!(blocks[at], Block::Incomplete { .. }) {
            at += 1;
            continue;
        }
        // A step the turn settled for lack of an end sits between the
        // narration and the problem, and ends nothing.
        let unfinished = |block: &Block| {
            matches!(block, Block::ToolCall { result: Some(result), .. }
                if crate::present::is_unfinished_step(result))
        };
        let run_start = blocks[..at]
            .iter()
            .rposition(|block| block.ends_run(true) && !unfinished(block))
            .map_or(0, |end| end + 1);
        let mut kept = Vec::with_capacity(at - run_start);
        let mut text = String::new();
        for block in blocks.drain(run_start..at) {
            match block {
                Block::Text { text: piece } => text.push_str(&piece),
                other => kept.push(other),
            }
        }
        narration.push_str(&text);
        let incomplete = run_start + kept.len();
        blocks.splice(run_start..run_start, kept);
        at = incomplete + 1;
    }
    narration
}

impl Transcript {
    /// The notices settled so far, taken out of the queue: for a consumer
    /// that says them at once (to a log, to stderr) rather than in order with
    /// the answer.
    pub fn take_notices(&mut self) -> Vec<String> {
        let mut notices = Vec::new();
        self.pending_blocks.retain(|block| match block {
            Block::System { text } => {
                notices.push(text.clone());
                false
            }
            _ => true,
        });
        notices
    }
}
