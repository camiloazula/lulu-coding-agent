//! A rejected draft is never the answer (design spec §9.5, [`crate::present`]
//! for the words): the text a capability's `before_finish` sent back becomes
//! one [`Block::RejectedDraft`] before the retry streams, and the reply the
//! person copies holds only what the run keeps.

use super::{Block, Transcript};
use crate::present;

/// The reply the run is writing, and what `/copy` and an incomplete turn
/// take of it.
#[derive(Debug, Default)]
pub struct ReplySoFar {
    /// What the model has written since the last tool call
    /// ([`Transcript::reply`]).
    pub last_response: String,
    /// `last_response` is the answer text streamed since the last tool
    /// call, which a rejection and an incomplete turn measure against
    /// (`Transcript::run_text`).
    pub copy_continues: bool,
    /// The turn (from 0) the reply started over in: when that turn has the
    /// last answer, `/copy` takes the reply, whole across a continuation, a
    /// thought or a notice, rather than the answer's blocks joined
    /// ([`Transcript::answer_back`]).
    pub(super) reply_turn: Option<usize>,
    /// The answer text of an incomplete turn that was narration, in solid
    /// bytes, until a consumer takes it ([`Transcript::take_narration`]).
    pub(super) narration_solid: usize,
}

impl Transcript {
    /// Collapse the draft a capability's `before_finish` just rejected into
    /// one [`Block::RejectedDraft`]. The draft is every `Text` block since the
    /// last block that is none of text, a thought or a notice (a thought or
    /// notice before its first text is not part of it, and one after is put
    /// back behind the row), and it may sit in three places, oldest first:
    /// blocks already taken, blocks settled and waiting, and the active
    /// block's tail. When taken blocks are replaced the result is `true` (the
    /// consumer draws them again). The retry's text opens a new `Text` block
    /// (nothing is left active), and the reply starts over so it holds only
    /// the final answer (but see below).
    ///
    /// With `draft_solid_bytes` the draft is only the end of that text
    /// ([`present::take_draft`]): what comes before it is an earlier part of a
    /// reply the run keeps (cut at the length limit and continued). It stays
    /// as text, and the row (`continues`) follows it; blocks already taken are
    /// touched only when the draft reaches back into them. The reply holds
    /// that earlier text, and the retry's carries on from it. The earlier part
    /// is still provisional: a rejection of the whole text (no count) reaches
    /// back over it and over such a row, and collapses it with the rest.
    pub(crate) fn reject_draft(
        &mut self,
        capability: String,
        reason: String,
        draft_solid_bytes: Option<usize>,
    ) -> bool {
        let reprint = self.collapse_tail(draft_solid_bytes, Some((capability, reason)));
        // The reply holds what the run keeps: nothing when it was all draft,
        // else what it held before the draft (taken text included), which the
        // retry's text carries on.
        if let Some(solid) = draft_solid_bytes {
            drop(present::take_draft(
                &mut self.reply_so_far.last_response,
                solid,
            ));
        } else {
            self.reply_so_far.last_response.clear();
        }
        self.reply_so_far.copy_continues = !self.reply_so_far.last_response.trim().is_empty();
        reprint
    }

    /// The answer text the model has streamed since the last tool call: what
    /// a rejected draft is looked for in, and what an incomplete turn's
    /// narration is. (Empty once a call has started and no text has followed.)
    pub(crate) fn run_text(&self) -> &str {
        if self.reply_so_far.copy_continues {
            &self.reply_so_far.last_response
        } else {
            ""
        }
    }

    /// Take out of the transcript the end of the text streamed since the last
    /// tool call: all of it (`None`) or from where `draft_solid_bytes` bytes
    /// that are not whitespace remain. With a `row` (a rejected draft's
    /// capability and reason) the taken text becomes that
    /// [`Block::RejectedDraft`]; without one it is dropped, as a reply's loop
    /// is (the notice that follows says it was). See [`Self::reject_draft`]
    /// for where the text may sit. `true` when blocks the consumer had taken
    /// were replaced.
    ///
    /// How far back the draft reaches is decided here, by counting that text,
    /// and never by what a consumer happened to take: a settled step, a
    /// thought, a notice or a row between the pieces of the text is passed
    /// over, and only a block that closes a turn's part (the person's message,
    /// the footer, a problem) stops the reach.
    pub(crate) fn collapse_tail(
        &mut self,
        draft_solid_bytes: Option<usize>,
        row: Option<(String, String)>,
    ) -> bool {
        self.flush_active();
        let need = draft_solid_bytes.unwrap_or_else(|| present::solid_bytes(self.run_text()));
        let taken_len = self.transcript_cells.len();
        let start = {
            let blocks: Vec<&Block> = self
                .transcript_cells
                .iter()
                .map(|cell| &cell.block)
                .chain(self.pending_blocks.iter())
                .collect();
            run_start(&blocks, need)
        };
        // The blocks from the first one holding the draft's text on, oldest
        // first, as `(block, taken)`.
        let mut body: Vec<(Block, bool)> = Vec::new();
        let reprint = start < taken_len;
        if reprint {
            body.extend(
                self.transcript_cells
                    .split_off(start)
                    .into_iter()
                    .map(|cell| (cell.block, true)),
            );
        }
        let pending_from = start.saturating_sub(taken_len);
        if start < taken_len + self.pending_blocks.len() {
            body.extend(
                self.pending_blocks
                    .split_off(pending_from)
                    .into_iter()
                    .map(|block| (block, false)),
            );
        }
        let mut text: String = body
            .iter()
            .filter_map(|(block, _)| match block {
                Block::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        // The reply's earlier part, when only the end of the text is the draft
        // (whitespace alone is none), and what sits before and after the
        // draft's start: a thought or notice before it stays with the earlier
        // part, one after it is put back behind the row.
        let mut kept: Vec<(Block, bool)> = Vec::new();
        let mut aside: Vec<(Block, bool)> = Vec::new();
        if let Some(solid) = draft_solid_bytes {
            let draft = present::take_draft(&mut text, solid);
            let mut left = if text.trim().is_empty() {
                0
            } else {
                text.len()
            };
            text = draft;
            let mut drafting = false;
            for (block, taken) in body {
                match block {
                    Block::Text { text: piece } if left >= piece.len() => {
                        left -= piece.len();
                        kept.push((Block::Text { text: piece }, taken));
                    }
                    Block::Text { text: mut piece } => {
                        if left > 0 {
                            piece.truncate(left);
                            kept.push((Block::Text { text: piece }, taken));
                            left = 0;
                        }
                        drafting = true;
                    }
                    other if drafting => aside.push((other, taken)),
                    other => kept.push((other, taken)),
                }
            }
        } else {
            aside.extend(
                body.into_iter()
                    .filter(|(block, _)| !matches!(block, Block::Text { .. })),
            );
        }
        // One block for each run of the earlier text.
        let mut before_row: Vec<(Block, bool)> = Vec::new();
        for (block, taken) in kept {
            match block {
                Block::Text { text: piece } => match before_row.last_mut() {
                    Some((Block::Text { text: run }, was)) => {
                        run.push_str(&piece);
                        *was |= taken;
                    }
                    _ => before_row.push((Block::Text { text: piece }, taken)),
                },
                other => before_row.push((other, taken)),
            }
        }
        let row = row.map(|(capability, reason)| Block::RejectedDraft {
            text,
            capability,
            reason,
            continues: draft_solid_bytes.is_some(),
        });
        if reprint {
            // Everything before the row goes where the taken text was, so the
            // row belongs right after it; the consumer draws it in place of
            // the draft. What was waiting stays waiting, behind the row.
            for (block, _) in before_row {
                self.mark_taken(block);
            }
            if let Some(block) = row {
                self.mark_taken(block);
            }
            for (block, taken) in aside {
                if taken {
                    self.mark_taken(block);
                } else {
                    self.pending_blocks.push(block);
                }
            }
        } else {
            self.pending_blocks
                .extend(before_row.into_iter().map(|(block, _)| block));
            self.pending_blocks.extend(row);
            self.pending_blocks
                .extend(aside.into_iter().map(|(block, _)| block));
        }
        reprint
    }

    /// Cut the last `bytes` of the run's text (`run`, a reply that began to
    /// repeat itself) out of the blocks still waiting, byte for byte: the loop
    /// is exactly those bytes, the indentation of its first line with them.
    /// Only when the waiting blocks hold all of `run`; a consumer that took
    /// part of it (and trimmed what it took) leaves bytes that no longer
    /// align, and `false` says to find the loop by its non-whitespace bytes.
    pub(crate) fn cut_untaken_tail(&mut self, bytes: usize, run: &str) -> bool {
        let mut at = self.pending_blocks.len();
        let mut have = 0;
        while at > 0 && have < run.len() {
            match &self.pending_blocks[at - 1] {
                Block::Text { text } => have += text.len(),
                block if block.ends_run() => break,
                _ => {}
            }
            at -= 1;
        }
        let joined: String = self.pending_blocks[at..]
            .iter()
            .filter_map(|block| match block {
                Block::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        if have != run.len() || joined != run || bytes > run.len() {
            return false;
        }
        let mut left = bytes;
        for block in self.pending_blocks[at..].iter_mut().rev() {
            if left == 0 {
                break;
            }
            if let Block::Text { text } = block {
                let before = text.len();
                present::drop_tail(text, left);
                left = left.saturating_sub(before - text.len());
            }
        }
        self.pending_blocks
            .retain(|block| !matches!(block, Block::Text { text } if text.is_empty()));
        true
    }

    /// Take the unfinished turn's narration out of `blocks` (what the
    /// transcript released since the turn ended incomplete): the answer text
    /// streamed since the last tool call was the model saying what it would
    /// do, never the answer, however the consumer took the blocks before it
    /// (a settled step between its pieces ends nothing). Returns it joined;
    /// `blocks` keep everything else, in order.
    pub fn take_narration(&mut self, blocks: &mut Vec<Block>) -> String {
        let Some(incomplete) = blocks
            .iter()
            .rposition(|block| matches!(block, Block::Incomplete { .. }))
        else {
            return String::new();
        };
        let need = std::mem::take(&mut self.reply_so_far.narration_solid);
        let refs: Vec<&Block> = blocks[..incomplete].iter().collect();
        let start = run_start(&refs, need);
        let mut narration = String::new();
        let mut kept = Vec::with_capacity(incomplete - start);
        for block in blocks.drain(start..incomplete) {
            match block {
                Block::Text { text } => narration.push_str(&text),
                other => kept.push(other),
            }
        }
        blocks.splice(start..start, kept);
        narration
    }
}

/// The index in `blocks` of the first answer text that holds any of the last
/// `need` bytes (that are not whitespace) of the text streamed since the last
/// call; `blocks.len()` when none does. Steps, thoughts, notices and rows are
/// passed over; a block that closes part of a turn stops the reach.
pub(super) fn run_start(blocks: &[&Block], mut need: usize) -> usize {
    let mut first = blocks.len();
    for (at, block) in blocks.iter().enumerate().rev() {
        if need == 0 {
            break;
        }
        match block {
            Block::Text { text } => {
                let solid = present::solid_bytes(text);
                if solid > 0 {
                    first = at;
                    need = need.saturating_sub(solid);
                }
            }
            block if block.ends_run() => break,
            _ => {}
        }
    }
    first
}
