//! What the editor is sent of a turn: the transcript's blocks in its
//! words, and the relay's sending of them.

use std::time::Instant;

use agent::turn::{Block, Transcript};
use agent::{first_line, present};

use super::super::{step, text_chunk, Result, SessionUpdate, ToolCallUpdate};
use super::TurnRelay;

/// What ACP keeps beside the transcript for one turn: what the editor has
/// been told that the transcript does not know. A replayed turn
/// (`history`) is said through one too, with nothing streamed.
pub(crate) struct Wire {
    pub(crate) turn: Transcript,
    /// Reasoning blocks sent as they streamed, which are dropped when they
    /// settle.
    pub(crate) streamed_thoughts: usize,
    /// Notices that wait behind held text and are said set apart from it by
    /// blank lines.
    pub(crate) set_apart: Vec<String>,
}

impl Wire {
    pub(crate) fn new(began: Instant) -> Self {
        let mut turn = Transcript::new();
        turn.begin_at(None, began);
        Self {
            turn,
            streamed_thoughts: 0,
            set_apart: Vec::new(),
        }
    }

    /// The updates that say `blocks` to the editor, in order: the answer and
    /// the thoughts, then the settled steps, then the footer or the problem.
    pub(crate) fn updates(
        &mut self,
        mut blocks: Vec<Block>,
        cwd: Option<&std::path::Path>,
    ) -> Vec<SessionUpdate> {
        let mut said = Vec::new();
        let mut steps = Vec::new();
        let mut last = Vec::new();
        // The model stopped before finishing: what it said it would do goes
        // to the thought stream, whole, ahead of the rest.
        let narration = self.turn.take_narration(&mut blocks);
        if !narration.is_empty() {
            said.push(SessionUpdate::AgentThoughtChunk(text_chunk(narration)));
        }
        // Answer text that only a thought sent as it streamed came between is
        // one message.
        let mut answer = String::new();
        for block in blocks {
            let ends_answer = match &block {
                Block::Text { .. } | Block::ToolCall { .. } => false,
                Block::Thinking { .. } => self.streamed_thoughts == 0,
                _ => true,
            };
            if ends_answer && !answer.is_empty() {
                said.push(SessionUpdate::AgentMessageChunk(text_chunk(
                    std::mem::take(&mut answer),
                )));
            }
            match block {
                Block::Text { text } => answer.push_str(&text),
                Block::Thinking { text, .. } => {
                    if self.streamed_thoughts > 0 {
                        self.streamed_thoughts -= 1;
                    } else if !text.is_empty() {
                        said.push(SessionUpdate::AgentThoughtChunk(text_chunk(text)));
                    }
                }
                // A draft the capability sent back: a thought, under its
                // reason, kept from merging with the thoughts that follow.
                Block::RejectedDraft {
                    text,
                    capability,
                    reason,
                    ..
                } => {
                    let notice = format!(
                        "\n{} {capability} rejected this draft: {}\n\n{text}\n",
                        present::glyph::RETRIED,
                        first_line(&reason)
                    );
                    said.push(SessionUpdate::AgentThoughtChunk(text_chunk(notice)));
                }
                Block::System { text } => {
                    let apart = self
                        .set_apart
                        .iter()
                        .position(|held| *held == text)
                        .map(|at| self.set_apart.remove(at))
                        .is_some();
                    let notice = present::notice(&text);
                    // Compacting is said as a thought: the notice of the
                    // compaction itself follows it.
                    let update = if text == present::COMPACTING {
                        SessionUpdate::AgentThoughtChunk(text_chunk(notice))
                    } else if apart {
                        SessionUpdate::AgentMessageChunk(text_chunk(format!("\n\n{notice}\n\n")))
                    } else {
                        SessionUpdate::AgentMessageChunk(text_chunk(notice))
                    };
                    said.push(update);
                }
                // A step still running has no end to report.
                Block::ToolCall {
                    call_id,
                    name,
                    label,
                    status,
                    result,
                    elapsed_ms,
                    ..
                } if status != agent::turn::ToolStatus::Running => {
                    let result = result.unwrap_or_default();
                    let held = match status {
                        agent::turn::ToolStatus::Held(held) => Some(held),
                        _ => None,
                    };
                    let mut fields = step::settled(&name, &label, &result, held, elapsed_ms, cwd);
                    // The guard's text is for the model: raw output is what the
                    // tool returned, and nothing ran.
                    if held.is_none() && !present::is_unfinished_step(&result) {
                        fields = fields.raw_output(serde_json::from_str(&result).ok());
                    }
                    steps.push(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                        call_id, fields,
                    )));
                }
                Block::Stats {
                    in_tok,
                    out_tok,
                    elapsed_ms,
                    work,
                } => {
                    let footer = present::work_footer(
                        work,
                        elapsed_ms,
                        u64::from(in_tok),
                        u64::from(out_tok),
                    );
                    last.push(SessionUpdate::AgentThoughtChunk(text_chunk(footer)));
                }
                // The TUI's problem block (§9.10): glyph and title, the
                // cause, the way forward; no resume on a second strike.
                Block::Incomplete { ending } => {
                    let problem = present::TurnProblem::incomplete(&ending);
                    last.push(SessionUpdate::AgentMessageChunk(text_chunk(
                        problem.text(&ending.detail(), true),
                    )));
                }
                // The terminal event says the rest (`finish_terminal_event`).
                _ => {}
            }
        }
        if !answer.is_empty() {
            said.push(SessionUpdate::AgentMessageChunk(text_chunk(answer)));
        }
        said.extend(steps);
        said.extend(last);
        said
    }
}

impl TurnRelay<'_> {
    /// Send what the transcript released, in the words the editor reads: the
    /// answer as messages, the thoughts and a rejected draft as thoughts, the
    /// settled steps as updates and the footer or the problem last.
    pub(crate) async fn send_blocks(&mut self, blocks: Vec<Block>) -> Result<()> {
        for update in self.wire.updates(blocks, self.cwd.as_deref()) {
            self.chunk_or_cancel_turn(update).await?;
        }
        Ok(())
    }

    /// Send the steps the transcript settled since: each is one update, at
    /// once, whatever text is held.
    pub(crate) async fn send_steps(&mut self) -> Result<()> {
        let steps = self.wire.turn.take_steps();
        self.send_blocks(steps).await
    }

    /// Send everything held once the turn has ended, without the cancel path.
    pub(crate) fn send_final(&mut self) -> Result<()> {
        let blocks = self.wire.turn.release();
        for update in self.wire.updates(blocks, self.cwd.as_deref()) {
            self.state.chunk(self.cx, self.session_id, update)?;
        }
        Ok(())
    }

    /// Send a live, nonterminal turn update. Once the agent has accepted the
    /// Chat, losing the ACP client cannot simply return: cancel and consume the
    /// turn through its true idle/error boundary so its remaining events cannot
    /// be mistaken for the next prompt's output.
    pub(crate) async fn chunk_or_cancel_turn(&mut self, update: SessionUpdate) -> Result<()> {
        match self.state.chunk(self.cx, self.session_id, update) {
            Ok(()) => Ok(()),
            Err(error) => {
                let _ = self.state.cancel_and_drain_turn(&mut self.rx).await;
                Err(error)
            }
        }
    }

    /// The agent went away (its event channel closed) with calls still
    /// running: each settles as stopped, so the editor shows none in
    /// progress after the turn, and nothing else the turn held is sent: the
    /// agent will not judge it (`Transcript::abandon`). The turn is over, so
    /// a send that fails ends it as any other.
    pub(crate) fn settle_stopped(&mut self) -> Result<()> {
        let steps = self.wire.turn.abandon();
        for update in self.wire.updates(steps, self.cwd.as_deref()) {
            self.state.chunk(self.cx, self.session_id, update)?;
        }
        Ok(())
    }

    /// Send the steps the turn settled, and nothing else it holds, once it
    /// has ended.
    pub(crate) fn send_final_steps(&mut self) -> Result<()> {
        let steps = self.wire.turn.take_steps();
        for update in self.wire.updates(steps, self.cwd.as_deref()) {
            self.state.chunk(self.cx, self.session_id, update)?;
        }
        Ok(())
    }
}
