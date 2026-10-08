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

    /// The steps still running, in the order they started: those parked in
    /// the live area (a step is parked when the next one opens), then the
    /// active block's.
    fn running_call_ids(&self) -> Vec<String> {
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
        running
    }

    /// Every step still running settles without its own end, as a failure
    /// that says `why` ([`agent::present::STEP_STOPPED`] when the turn
    /// stopped, [`agent::present::STEP_NO_RESULT`] when it finished), in the
    /// order they started, so none reads `running` once the turn is over.
    pub(crate) fn settle_running_steps(&mut self, why: &str) {
        for call_id in self.running_call_ids() {
            self.settle_unfinished(&call_id, why, None);
        }
    }

    /// The user denied `call_id`'s call, which stops the turn. Its step
    /// settles as denied and every other step still running as stopped, all
    /// at once and in the order they started, so the rows read in start
    /// order whichever call was denied. `unstarted` is as for
    /// [`Self::settle_unfinished`]; a call whose start has not arrived
    /// started last.
    pub(crate) fn deny_step(
        &mut self,
        call_id: &str,
        unstarted: Option<(String, agent::ToolLabel, serde_json::Value)>,
    ) {
        let running = self.running_call_ids();
        let at = running
            .iter()
            .position(|id| id == call_id)
            .unwrap_or(running.len());
        for id in &running[..at] {
            self.settle_unfinished(id, agent::present::STEP_STOPPED, None);
        }
        self.settle_unfinished(call_id, agent::present::STEP_DENIED, unstarted);
        for id in running.iter().skip(at + 1) {
            self.settle_unfinished(id, agent::present::STEP_STOPPED, None);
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
            // Reset the /copy buffer so it captures this answer, not whatever
            // was in a previous turn or before a tool call; unless this text
            // carries on the reply so far (after a thought or a notice, or
            // after a rejected draft left the earlier part standing).
            if !self.conversation.copy_continues {
                self.conversation.last_response.clear();
            }
        }
        if let Some(TurnBlock::Text { text }) = &mut self.conversation.active_block {
            text.push_str(data);
            self.conversation.last_response.push_str(data);
            self.conversation.copy_continues = true;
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
    /// `/copy` starts over so it holds only the final answer (but see below).
    ///
    /// With `draft_solid_bytes` the draft is only the end of that text
    /// ([`agent::present::take_draft`]): what comes before it is an earlier
    /// part of a reply the run keeps (cut at the length limit and continued).
    /// It stays shown, as text, and the row (`continues`) follows it;
    /// paragraphs already printed are touched only when the draft reaches back
    /// into them. `/copy` holds that earlier text, and the retry's carries on
    /// from it. The earlier part is still provisional: a rejection of the
    /// whole text (no count) reaches back over it and over such a row, and
    /// collapses it with the rest.
    pub(crate) fn reject_draft(
        &mut self,
        capability: String,
        reason: String,
        draft_solid_bytes: Option<usize>,
    ) {
        self.collapse_tail(draft_solid_bytes, Some((capability, reason)));
        // `/copy` holds the reply the run keeps: nothing when it was all
        // draft, else what it held before the draft (printed paragraphs
        // included), which the retry's text carries on.
        if let Some(solid) = draft_solid_bytes {
            drop(agent::present::take_draft(
                &mut self.conversation.last_response,
                solid,
            ));
        } else {
            self.conversation.last_response.clear();
        }
        self.conversation.copy_continues = !self.conversation.last_response.trim().is_empty();
    }

    /// Take off the screen the end of the text held since the last block that
    /// is none of text, a thought or a notice: all of it (`None`) or from
    /// where `draft_solid_bytes` bytes that are not whitespace remain. With a
    /// `row` (a rejected draft's capability and reason) the taken text becomes
    /// that [`TurnBlock::RejectedDraft`]; without one it is dropped, as a
    /// reply's loop is (the notice that follows says it was). See
    /// [`Self::reject_draft`] for where the text may sit.
    pub(crate) fn collapse_tail(
        &mut self,
        draft_solid_bytes: Option<usize>,
        row: Option<(String, String)>,
    ) {
        self.flush_active();
        // A row that kept an earlier part of the reply before it does not end
        // the run for a rejection of the whole text.
        let passes_rows = draft_solid_bytes.is_none();
        let ends_run = |block: &TurnBlock| match block {
            TurnBlock::Text { .. } | TurnBlock::Thinking { .. } | TurnBlock::System { .. } => false,
            TurnBlock::RejectedDraft {
                continues: true, ..
            } => !passes_rows,
            _ => true,
        };
        // The run of text, thoughts and notices at the end, oldest first, as
        // `(block, printed)`: it may sit in the printed cells and in the
        // blocks waiting to be printed (the active block was just finalized
        // into them).
        let pending = &mut self.conversation.pending_blocks;
        let run_start = pending.iter().rposition(ends_run).map_or(0, |at| at + 1);
        let mut items: Vec<(TurnBlock, bool)> = pending
            .split_off(run_start)
            .into_iter()
            .map(|block| (block, false))
            .collect();
        // Printed cells are part of the draft only when nothing else is
        // waiting between them and the tail, and the draft reaches them.
        let unprinted: usize = items
            .iter()
            .map(|(block, _)| match block {
                TurnBlock::Text { text } => agent::present::solid_bytes(text),
                _ => 0,
            })
            .sum();
        let reaches_printed = draft_solid_bytes.is_none_or(|solid| solid > unprinted);
        let mut reprint = false;
        if pending.is_empty() && reaches_printed {
            let cells = &mut self.conversation.transcript_cells;
            let run_start = cells
                .iter()
                .rposition(|cell| ends_run(&cell.block))
                .map_or(0, |at| at + 1);
            let first_text = cells[run_start..]
                .iter()
                .position(|cell| matches!(cell.block, TurnBlock::Text { .. }));
            if let Some(offset) = first_text {
                reprint = true;
                let mut printed: Vec<(TurnBlock, bool)> = cells
                    .split_off(run_start + offset)
                    .into_iter()
                    .map(|cell| (cell.block, true))
                    .collect();
                printed.append(&mut items);
                items = printed;
            }
        }
        // What comes before the run's first text (a thought, a notice) is not
        // part of the draft: it stays before the row.
        let first_text = items
            .iter()
            .position(|(block, _)| matches!(block, TurnBlock::Text { .. }))
            .unwrap_or(0);
        let body = items.split_off(first_text);
        self.conversation
            .pending_blocks
            .extend(items.into_iter().map(|(block, _)| block));
        let mut text: String = body
            .iter()
            .filter_map(|(block, _)| match block {
                TurnBlock::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        // The reply's earlier part, when only the end of the text is the draft
        // (whitespace alone is none), and what sits before and after the
        // draft's start: a thought or notice before it stays with the earlier
        // part, one after it is put back behind the row.
        let mut kept: Vec<(TurnBlock, bool)> = Vec::new();
        let mut aside: Vec<(TurnBlock, bool)> = Vec::new();
        if let Some(solid) = draft_solid_bytes {
            let draft = agent::present::take_draft(&mut text, solid);
            let mut left = if text.trim().is_empty() {
                0
            } else {
                text.len()
            };
            text = draft;
            let mut drafting = false;
            for (block, printed) in body {
                match block {
                    TurnBlock::Text { text: piece } if left >= piece.len() => {
                        left -= piece.len();
                        kept.push((TurnBlock::Text { text: piece }, printed));
                    }
                    TurnBlock::Text { text: mut piece } => {
                        if left > 0 {
                            piece.truncate(left);
                            kept.push((TurnBlock::Text { text: piece }, printed));
                            left = 0;
                        }
                        drafting = true;
                    }
                    other if drafting => aside.push((other, printed)),
                    other => kept.push((other, printed)),
                }
            }
        } else {
            aside.extend(
                body.into_iter()
                    .filter(|(block, _)| !matches!(block, TurnBlock::Text { .. })),
            );
        }
        // One block for each run of the earlier text.
        let mut before_row: Vec<(TurnBlock, bool)> = Vec::new();
        for (block, printed) in kept {
            match block {
                TurnBlock::Text { text: piece } => match before_row.last_mut() {
                    Some((TurnBlock::Text { text: run }, was)) => {
                        run.push_str(&piece);
                        *was |= printed;
                    }
                    _ => before_row.push((TurnBlock::Text { text: piece }, printed)),
                },
                other => before_row.push((other, printed)),
            }
        }
        let block = row.map(|(capability, reason)| TurnBlock::RejectedDraft {
            text,
            capability,
            reason,
            continues: draft_solid_bytes.is_some(),
        });
        if reprint {
            // Everything before the row goes where the printed text was, so the
            // row belongs right after it; the reflow prints it in place of
            // the draft. What was waiting stays waiting, behind the row.
            for (block, _) in before_row {
                self.push_transcript_cell(block);
            }
            if let Some(block) = block {
                self.push_transcript_cell(block);
            }
            for (aside, printed) in aside {
                if printed {
                    self.push_transcript_cell(aside);
                } else {
                    self.conversation.pending_blocks.push(aside);
                }
            }
            self.conversation.reflow.schedule(None);
        } else {
            let pending = &mut self.conversation.pending_blocks;
            pending.extend(before_row.into_iter().map(|(block, _)| block));
            pending.extend(block);
            pending.extend(aside.into_iter().map(|(block, _)| block));
        }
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
