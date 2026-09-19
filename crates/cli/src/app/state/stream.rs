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
