//! What a consumer that cannot take a block back may send, and when.
//!
//! A frontend that shows text as it streams can redraw it when a capability
//! rejects the draft ([`Transcript::reject_draft`]). One that sends it over a
//! wire (ACP, one-shot's stdout) cannot, so it holds the answer until it
//! knows what the text is: [`Transcript::take_final`] hands over only the
//! blocks no rejection can reach any more, and [`Transcript::release`] the
//! rest once the segment ends (a call starts, the run ends). What a rejection
//! can reach is the answer text streamed since the last tool call, counted in
//! `Transcript::run_text`, wherever the consumer's own taking has put the
//! blocks around it.

use super::draft::run_start;
use super::{Block, Transcript};

/// A block that was taken by its consumer (printed, sent), with an id no
/// other taken block shares, so a frontend can keep what it made of it (a
/// rendering cache) without comparing blocks.
#[derive(Debug, Clone)]
pub struct TakenBlock {
    pub id: u64,
    pub block: Block,
}

impl Transcript {
    /// The settled blocks not yet taken, oldest first.
    pub fn take_pending(&mut self) -> Vec<Block> {
        std::mem::take(&mut self.pending_blocks)
    }

    /// Record `block` as taken (drawn, sent) and give it its id.
    pub fn mark_taken(&mut self, block: Block) {
        let id = self.next_id;
        self.next_id += 1;
        self.transcript_cells.push(TakenBlock { id, block });
        self.trim_taken();
    }

    pub(super) fn trim_taken(&mut self) {
        if self.transcript_cells.len() > self.taken_cap {
            let excess = self.transcript_cells.len() - self.taken_cap;
            self.transcript_cells.drain(0..excess);
            self.dropped += excess;
        }
    }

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
    /// answer text of the reply still open (a draft takes that text back, with
    /// whatever sits behind it). When the turn is over that is all of them.
    pub fn take_final(&mut self) -> Vec<Block> {
        if !self.live.streaming {
            return self.take_pending();
        }
        // The text still streaming is part of the reply too, and counts first.
        let streaming = match &self.active_block {
            Some(Block::Text { text }) => crate::present::solid_bytes(text),
            _ => 0,
        };
        let need = crate::present::solid_bytes(self.run_text()).saturating_sub(streaming);
        let first = {
            let blocks: Vec<&Block> = self.pending_blocks.iter().collect();
            run_start(&blocks, need)
        };
        self.pending_blocks.drain(..first).collect()
    }

    /// The settled steps, taken out of the queue wherever they sit: a step
    /// never waits behind text, because no rejection takes a step back. (They
    /// leave the reach of a rejection as they leave: it is counted in text,
    /// not looked for between blocks.)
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
