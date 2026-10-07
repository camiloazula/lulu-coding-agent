use crate::app::App;
use crate::turn::TurnBlock;

impl App {
    /// Finalize the active block. For Text/Thinking, the trailing partial
    /// line (if any) is pushed to `pending_blocks`. The joiner pass in
    /// `pending_lines` is responsible for the blank line that separates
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
            elapsed_ms: elapsed_ms @ None,
            ..
        } = &mut block
        {
            if let Some(start) = self.turn.thinking_started_at.take() {
                *elapsed_ms = Some(start.elapsed().as_millis() as u64);
            }
        }
        if !drop_empty {
            self.conversation.pending_blocks.push(block);
        }
        // Spacing between this finalized block and whatever lands next
        // is handled by the joiner in `pending_lines`. No trailing
        // separator pushed here.
    }

    /// A step still running when text, reasoning or another step opens a
    /// block of its own leaves the active block for the live area's running
    /// steps rather than being printed running: its `ToolEnd` prints it
    /// once, settled.
    pub(crate) fn park_running_step(&mut self) {
        if matches!(
            self.conversation.active_block,
            Some(TurnBlock::ToolCall {
                status: crate::turn::ToolStatus::Running,
                ..
            })
        ) {
            if let Some(step) = self.conversation.active_block.take() {
                self.conversation.running_steps.push(step);
            }
        }
    }

    /// The step `call_id` settled with `result` after `elapsed_ms`, if it is
    /// one the live area kept running: it leaves the live area to be
    /// printed. `false` when no running step has that id.
    pub(crate) fn settle_running_step(
        &mut self,
        call_id: &str,
        status: crate::turn::ToolStatus,
        result: String,
        elapsed: Option<u64>,
    ) -> bool {
        let Some(at) = self.conversation.running_steps.iter().position(
            |step| matches!(step, TurnBlock::ToolCall { call_id: id, .. } if id == call_id),
        ) else {
            return false;
        };
        let mut step = self.conversation.running_steps.remove(at);
        if let TurnBlock::ToolCall {
            status: s,
            result: r,
            elapsed_ms,
            ..
        } = &mut step
        {
            *s = status;
            *r = Some(result);
            *elapsed_ms = elapsed;
        }
        // Whatever is active closes first, so the step prints after it; a
        // step still running there stays live too.
        self.park_running_step();
        self.flush_active();
        self.conversation.pending_blocks.push(step);
        true
    }

    /// Settle `call_id`'s step without its own end, as a failure that says
    /// `why` ([`agent::present::STEP_DENIED`]): in the active block, among
    /// the running steps, or, when its start has not arrived yet, as a new
    /// step drawn from `unstarted` (its tool, label and arguments). A
    /// `ToolStart` or `ToolEnd` that arrives for it later changes nothing.
    pub(crate) fn settle_unfinished(
        &mut self,
        call_id: &str,
        why: &str,
        unstarted: Option<(String, agent::ToolLabel, serde_json::Value)>,
    ) {
        if !self.turn.settled_calls.insert(call_id.to_string()) {
            return;
        }
        let result = agent::present::unfinished_step(why);
        let elapsed = self
            .turn
            .started_tools
            .remove(call_id)
            .map(|tool| tool.at.elapsed().as_millis() as u64);
        if let Some(TurnBlock::ToolCall {
            call_id: active,
            status,
            result: settled,
            elapsed_ms,
            ..
        }) = self.conversation.active_block.as_mut()
        {
            if active == call_id {
                *status = crate::turn::ToolStatus::Error;
                *settled = Some(result);
                *elapsed_ms = elapsed;
                self.flush_active();
                return;
            }
        }
        if self.settle_running_step(
            call_id,
            crate::turn::ToolStatus::Error,
            result.clone(),
            elapsed,
        ) {
            return;
        }
        if let Some((name, label, args)) = unstarted {
            self.park_running_step();
            self.flush_active();
            self.conversation.pending_blocks.push(TurnBlock::ToolCall {
                call_id: call_id.to_string(),
                name,
                label,
                args,
                status: crate::turn::ToolStatus::Error,
                result: Some(result),
                elapsed_ms: None,
            });
        }
    }

    /// The turn stopped (Esc, a deny's stop, a failed run): every step still
    /// running settles as stopped ([`agent::present::STEP_STOPPED`]), so none
    /// reads `running` under the stop.
    pub(crate) fn stop_running_steps(&mut self) {
        let mut running: Vec<String> = self
            .conversation
            .running_steps
            .iter()
            .filter_map(|step| match step {
                TurnBlock::ToolCall { call_id, .. } => Some(call_id.clone()),
                _ => None,
            })
            .collect();
        if let Some(TurnBlock::ToolCall {
            call_id,
            status: crate::turn::ToolStatus::Running,
            ..
        }) = &self.conversation.active_block
        {
            running.push(call_id.clone());
        }
        for call_id in running {
            self.settle_unfinished(&call_id, agent::present::STEP_STOPPED, None);
        }
    }

    /// The turn ended with steps that never settled: they are printed as
    /// they stand, with how long they had run, as a step the active block
    /// held would be.
    pub(crate) fn release_running_steps(&mut self) {
        let mut steps = std::mem::take(&mut self.conversation.running_steps);
        for step in &mut steps {
            if let TurnBlock::ToolCall {
                call_id,
                elapsed_ms,
                ..
            } = step
            {
                *elapsed_ms = self
                    .turn
                    .started_tools
                    .get(call_id.as_str())
                    .map(|tool| tool.at.elapsed().as_millis() as u64);
            }
        }
        self.conversation.pending_blocks.extend(steps);
    }

    /// Append `data` to the active block when it's already Text, or finalize
    /// whatever else was active and start a new Text block. The accumulated
    /// `text` is what has not reached scrollback yet: `collect_streaming_lines`
    /// peels off each markdown block as it closes and prints it.
    pub(crate) fn append_text(&mut self, data: &str) {
        let starting_new = !matches!(self.conversation.active_block, Some(TurnBlock::Text { .. }));
        if starting_new {
            self.park_running_step();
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
    /// the last block that is none of text, a thought or a notice (a thought
    /// or notice before its first text is not part of it, and one after is put
    /// back behind the row), and it may sit in three places, oldest first:
    /// paragraphs already peeled into `transcript_cells` (and printed), blocks
    /// finalized into `pending_blocks`, and the active block's tail. When
    /// printed cells are replaced, a reflow reprints scrollback without them.
    /// The retry's text opens a new `Text` block (nothing is left active), and
    /// `/copy` starts over so it holds only the final answer.
    pub(crate) fn reject_draft(&mut self, capability: String, reason: String) {
        self.flush_active();
        // The run of text, thoughts and notices at the end, oldest first. A
        // notice (a cut's, say) is set aside like a thought. A thought
        // before the draft's first text stays before the row; one between or
        // after its pieces is not part of it and is put back behind the row.
        let pending = &mut self.conversation.pending_blocks;
        let run_start = pending
            .iter()
            .rposition(|block| {
                !matches!(
                    block,
                    TurnBlock::Text { .. } | TurnBlock::Thinking { .. } | TurnBlock::System { .. }
                )
            })
            .map_or(0, |at| at + 1);
        let mut run = pending.split_off(run_start);
        let draft_start = run
            .iter()
            .position(|block| matches!(block, TurnBlock::Text { .. }))
            .unwrap_or(0);
        let drafted = run.split_off(draft_start);
        pending.extend(run);
        let mut pieces = Vec::new();
        let mut thoughts = Vec::new();
        for block in drafted {
            match block {
                TurnBlock::Text { text } => pieces.push(text),
                thought => thoughts.push(thought),
            }
        }
        // Newest first, as the printed cells below are collected.
        pieces.reverse();
        // Printed cells are part of the draft only when nothing else is
        // waiting between them and the tail.
        let mut reprint = false;
        // Printed thoughts and notices after the draft's first printed text
        // are set aside the same way, and put back behind the row.
        let mut printed_aside = Vec::new();
        if pending.is_empty() {
            let cells = &mut self.conversation.transcript_cells;
            let run_start = cells
                .iter()
                .rposition(|cell| {
                    !matches!(
                        cell.block,
                        TurnBlock::Text { .. }
                            | TurnBlock::Thinking { .. }
                            | TurnBlock::System { .. }
                    )
                })
                .map_or(0, |at| at + 1);
            let first_text = cells[run_start..]
                .iter()
                .position(|cell| matches!(cell.block, TurnBlock::Text { .. }));
            if let Some(offset) = first_text {
                reprint = true;
                let mut printed = Vec::new();
                for cell in cells.split_off(run_start + offset) {
                    match cell.block {
                        TurnBlock::Text { text } => printed.push(text),
                        block => printed_aside.push(block),
                    }
                }
                // Newest first, as the unprinted pieces are.
                pieces.extend(printed.into_iter().rev());
            }
        }
        pieces.reverse();
        let block = TurnBlock::RejectedDraft {
            text: pieces.concat(),
            capability,
            reason,
        };
        if reprint {
            // `pending_blocks` is empty, so the row belongs right after the
            // remaining cells; the reflow prints it in place of the draft.
            self.push_transcript_cell(block);
            for aside in printed_aside {
                self.push_transcript_cell(aside);
            }
            self.conversation.reflow.schedule(None);
        } else {
            self.conversation.pending_blocks.push(block);
        }
        self.conversation.pending_blocks.extend(thoughts);
        self.conversation.last_response.clear();
    }

    /// Same shape as `append_text`, for Thinking deltas. A settled thought is
    /// one row; the detail view (`ctrl+o`) shows its text.
    pub(crate) fn append_thinking(&mut self, data: &str) {
        if !matches!(
            self.conversation.active_block,
            Some(TurnBlock::Thinking { .. })
        ) {
            self.park_running_step();
            self.flush_active();
            self.conversation.active_block = Some(TurnBlock::Thinking {
                text: String::new(),
                elapsed_ms: None,
            });
            self.turn.thinking_started_at = Some(std::time::Instant::now());
        }
        if let Some(TurnBlock::Thinking { text, .. }) = &mut self.conversation.active_block {
            text.push_str(data);
        }
    }
}
