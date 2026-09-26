use crate::app::App;
use crate::turn::TurnBlock;

impl App {
    /// Finalize the active block. For Text/Thinking, the trailing partial
    /// line (if any) is pushed to `pending_blocks`. The joiner pass in
    /// `flush_pending` is responsible for the blank line that separates
    /// this block from the next — uniform block spacing applied at the
    /// join site, not baked into each renderer.
    pub(crate) fn flush_active(&mut self) {
        let Some(mut block) = self.conversation.active_block.take() else {
            return;
        };
        let drop_empty = match &block {
            TurnBlock::Text { text } => text.is_empty(),
            TurnBlock::Thinking { text, .. } => text.is_empty(),
            _ => false,
        };
        // Settle a Thinking block: stamp the elapsed wall-clock so the
        // compact `◇ Thought for Xs` row in scrollback shows real time.
        // The turn-total token count is recorded separately by the Done
        // event via the Stats block.
        if let TurnBlock::Thinking {
            elapsed_ms,
            expanded,
            ..
        } = &mut block
        {
            if elapsed_ms.is_none() {
                if let Some(start) = self.turn.thinking_started_at.take() {
                    *elapsed_ms = Some(start.elapsed().as_millis() as u64);
                }
            }
            // Inherit the turn's current view state so a block settling after a
            // mid-turn `Ctrl+R` comes in expanded (or collapsed) to match.
            *expanded = self.turn.thinking_expanded;
        }
        if !drop_empty {
            self.conversation.pending_blocks.push(block);
        }
        // Spacing between this finalized block and whatever lands next
        // is handled by the joiner in `flush_pending`. No trailing
        // separator pushed here.
    }

    /// Append `data` to the active block when it's already Text, or finalize
    /// whatever else was active and start a new Text block. The accumulated
    /// `text` is just the *partial trailing line* — `drain_streaming_lines`
    /// peels off complete lines and pushes them to scrollback as they form.
    pub(crate) fn append_text(&mut self, data: &str) {
        let starting_new = !matches!(self.conversation.active_block, Some(TurnBlock::Text { .. }));
        if starting_new {
            self.flush_active();
            self.conversation.active_block = Some(TurnBlock::Text {
                text: String::new(),
            });
            // Reset the /copy buffer so it captures just this Text block's
            // content, not whatever was in a previous turn.
            self.conversation.last_response.clear();
        }
        if let Some(TurnBlock::Text { text }) = &mut self.conversation.active_block {
            text.push_str(data);
            self.conversation.last_response.push_str(data);
        }
    }

    /// Collapse the draft a capability's `before_finish` just rejected into
    /// one [`TurnBlock::RejectedDraft`]. The draft is every `Text` block since
    /// the last other block, and it may sit in three places, oldest first:
    /// paragraphs already peeled into `transcript_cells` (and printed), blocks
    /// finalized into `pending_blocks`, and the active block's tail. When
    /// printed cells are replaced, a reflow reprints scrollback without them.
    /// The retry's text opens a new `Text` block (nothing is left active), and
    /// `/copy` starts over so it holds only the final answer.
    pub(crate) fn reject_draft(&mut self, capability: String, reason: String) {
        self.flush_active();
        // Pieces of the draft, newest first.
        let mut pieces = Vec::new();
        let pending = &mut self.conversation.pending_blocks;
        while matches!(pending.last(), Some(TurnBlock::Text { .. })) {
            if let Some(TurnBlock::Text { text }) = pending.pop() {
                pieces.push(text);
            }
        }
        // Printed cells are part of the draft only when nothing else is
        // waiting between them and the tail.
        let mut reprint = false;
        if pending.is_empty() {
            let cells = &mut self.conversation.transcript_cells;
            while cells
                .last()
                .is_some_and(|cell| matches!(cell.block, TurnBlock::Text { .. }))
            {
                if let Some(TurnBlock::Text { text }) = cells.pop().map(|cell| cell.block) {
                    pieces.push(text);
                    reprint = true;
                }
            }
        }
        pieces.reverse();
        let block = TurnBlock::RejectedDraft {
            text: pieces.concat(),
            capability,
            reason,
            // Match the turn's Ctrl+R state, as a settling thought does.
            expanded: self.turn.thinking_expanded,
        };
        if reprint {
            // `pending_blocks` is empty, so the row belongs right after the
            // remaining cells; the reflow prints it in place of the draft.
            self.push_transcript_cell(block);
            self.conversation.reflow.schedule(None);
        } else {
            self.conversation.pending_blocks.push(block);
        }
        self.conversation.last_response.clear();
    }

    /// Same shape as `append_text`, for Thinking deltas. Thinking blocks default
    /// to collapsed; `Ctrl+R` expands an individual block. (There is no global
    /// compact/expanded preference — see `capability-thinking`.)
    pub(crate) fn append_thinking(&mut self, data: &str) {
        if !matches!(
            self.conversation.active_block,
            Some(TurnBlock::Thinking { .. })
        ) {
            self.flush_active();
            let expanded = false;
            self.conversation.active_block = Some(TurnBlock::Thinking {
                text: String::new(),
                elapsed_ms: None,
                expanded,
            });
            self.turn.thinking_started_at = Some(std::time::Instant::now());
        }
        if let Some(TurnBlock::Thinking { text, .. }) = &mut self.conversation.active_block {
            text.push_str(data);
        }
    }
}
