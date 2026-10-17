//! A rejected draft is never the answer (design spec §9.5, [`crate::present`]
//! for the words): the text a capability's `before_finish` sent back becomes
//! one [`Block::RejectedDraft`] before the retry streams, and the reply the
//! person copies holds only what the run keeps.

use super::{Block, Transcript};
use crate::present;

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
            drop(present::take_draft(&mut self.last_response, solid));
        } else {
            self.last_response.clear();
        }
        self.copy_continues = !self.last_response.trim().is_empty();
        reprint
    }

    /// Take out of the transcript the end of the text held since the last
    /// block that is none of text, a thought or a notice: all of it (`None`) or
    /// from where `draft_solid_bytes` bytes that are not whitespace remain.
    /// With a `row` (a rejected draft's capability and reason) the taken text
    /// becomes that [`Block::RejectedDraft`]; without one it is dropped, as a
    /// reply's loop is (the notice that follows says it was). See
    /// [`Self::reject_draft`] for where the text may sit. `true` when blocks
    /// the consumer had taken were replaced.
    pub(crate) fn collapse_tail(
        &mut self,
        draft_solid_bytes: Option<usize>,
        row: Option<(String, String)>,
    ) -> bool {
        self.flush_active();
        // A row that kept an earlier part of the reply before it does not end
        // the run for a rejection of the whole text.
        let passes_rows = draft_solid_bytes.is_none();
        // The run of text, thoughts and notices at the end, oldest first, as
        // `(block, taken)`: it may sit in the taken blocks and in the blocks
        // waiting (the active block was just finalized into them).
        let run_start = self
            .pending_blocks
            .iter()
            .rposition(|block| block.ends_run(passes_rows))
            .map_or(0, |at| at + 1);
        let mut items: Vec<(Block, bool)> = self
            .pending_blocks
            .split_off(run_start)
            .into_iter()
            .map(|block| (block, false))
            .collect();
        // Cell blocks are part of the draft only when nothing else is waiting
        // between them and the tail, and the draft reaches them.
        let untaken: usize = items
            .iter()
            .map(|(block, _)| match block {
                Block::Text { text } => present::solid_bytes(text.as_str()),
                _ => 0,
            })
            .sum();
        let reaches_taken = draft_solid_bytes.is_none_or(|solid| solid > untaken);
        let mut reprint = false;
        if self.pending_blocks.is_empty() && reaches_taken {
            let run_start = self
                .transcript_cells
                .iter()
                .rposition(|entry| entry.block.ends_run(passes_rows))
                .map_or(0, |at| at + 1);
            let first_text = self.transcript_cells[run_start..]
                .iter()
                .position(|entry| matches!(entry.block, Block::Text { .. }));
            if let Some(offset) = first_text {
                reprint = true;
                let mut taken: Vec<(Block, bool)> = self
                    .transcript_cells
                    .split_off(run_start + offset)
                    .into_iter()
                    .map(|entry| (entry.block, true))
                    .collect();
                taken.append(&mut items);
                items = taken;
            }
        }
        // What comes before the run's first text (a thought, a notice) is not
        // part of the draft: it stays before the row.
        let first_text = items
            .iter()
            .position(|(block, _)| matches!(block, Block::Text { .. }))
            .unwrap_or(0);
        let body = items.split_off(first_text);
        self.pending_blocks
            .extend(items.into_iter().map(|(block, _)| block));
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
}
