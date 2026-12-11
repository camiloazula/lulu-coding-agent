//! The reducer's turns, kept as the transcript draws them: owned, and
//! shared by block, so a frame after one more event copies only what the
//! event changed.
//!
//! `Transcript::turns` borrows the reducer for one call and costs the whole
//! conversation each time it runs (a turn's facts count every edit's
//! lines). The list asks for a few rows at a time, many times a second, so
//! it reads this snapshot instead and refreshes it once per batch of
//! events. A finished turn never changes again and is not read twice.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

use agent::turn::job::{self, JobLinks};
use agent::turn::trace::{steps_of, CallRef, StepRef};
use agent::turn::{steps, Block, ToolStatus, TurnView};

/// One block, and what it was when it was taken: if the stamp is the same
/// the next time, the block is the same.
#[derive(Debug, Clone)]
pub(super) struct Entry {
    pub block: Arc<Block>,
    pub stamp: u64,
    /// The calls it is, as the trace and the pane know them
    /// (`agent::turn::trace::steps_of`): one for a call, one for each read
    /// of a folded run, none for any other block.
    pub calls: Vec<CallRef>,
}

/// One turn, as the app lists it (`agent::turn::TurnView`, owned).
#[derive(Debug, Clone)]
pub(super) struct FrameTurn {
    /// What the person said; `None` for a turn nobody asked for.
    pub message: Option<String>,
    /// The turn's blocks, the person's message first.
    pub blocks: Vec<Entry>,
    pub done: bool,
    /// How many steps its work ran, and the lines the work's edits added and
    /// removed (`agent::turn::TurnView`): a `!cmd` printed after the turn is
    /// not one of them.
    pub steps: usize,
    pub added: usize,
    pub removed: usize,
    pub elapsed_ms: Option<u64>,
    /// The turn ended in a stop, an early end or a failure.
    pub problem: bool,
    /// Replayed from a saved session: your message and the answer only.
    pub saved: bool,
    /// The blocks of the turn's work, by place in `blocks`: from after your
    /// message to where its answer begins (`agent::turn::work_end`: the last
    /// step and the thoughts right after it). Empty for a turn that ran no
    /// step.
    pub work: Range<usize>,
    /// How many blocks the reducer held for the turn, and the stamp of the
    /// last one when the frame last read it: a done turn that still holds
    /// the same is not read again; one that was given another (a command's
    /// output lands in the turn before it) is.
    pub raw_len: usize,
    pub last_stamp: u64,
}

/// The conversation's turns, oldest first.
#[derive(Debug, Clone, Default)]
pub(super) struct Frame {
    pub turns: Vec<FrameTurn>,
    /// Which `bash` step started a background job and which `wait` and
    /// `stop` steps are about it (`agent::turn::job`), read from every step
    /// the frame holds.
    pub jobs: JobLinks,
    /// What `jobs` was read from ([`jobs_stamp`]).
    jobs_stamp: Option<u64>,
}

impl Frame {
    /// Bring the frame up to `turns`. A turn that was done, still is and
    /// holds the blocks it held has not changed; any other is compared block
    /// by block.
    pub(super) fn sync(&mut self, turns: &[TurnView<'_>]) {
        self.turns.truncate(turns.len());
        for (at, view) in turns.iter().enumerate() {
            match self.turns.get_mut(at) {
                Some(kept) if kept.done && view.done && kept.holds(view) => {}
                Some(kept) => kept.refresh(at, view),
                None => self.turns.push(FrameTurn::of(at, view)),
            }
        }
        // The ties are read again only when a call or a result they come from
        // is not what it was: not as a command prints, which is every sync
        // while a turn runs.
        let read = jobs_stamp(&self.turns);
        if self.jobs_stamp != Some(read) {
            self.jobs = self.read_jobs();
            self.jobs_stamp = Some(read);
        }
    }

    /// The ties of every step of the conversation to its background job,
    /// each step by the name the trace gives it.
    fn read_jobs(&self) -> JobLinks {
        let steps = self
            .turns
            .iter()
            .flat_map(|turn| &turn.blocks)
            .flat_map(|entry| {
                let members: &[Block] = match &*entry.block {
                    Block::Steps { steps } => steps,
                    block @ Block::ToolCall { .. } => std::slice::from_ref(block),
                    _ => &[],
                };
                entry.calls.iter().cloned().zip(members.iter())
            });
        job::links(steps)
    }
}

impl FrameTurn {
    fn of(at: usize, view: &TurnView<'_>) -> Self {
        let mut turn = Self {
            message: None,
            blocks: Vec::new(),
            done: false,
            steps: 0,
            added: 0,
            removed: 0,
            elapsed_ms: None,
            problem: false,
            saved: false,
            work: 0..0,
            raw_len: 0,
            last_stamp: 0,
        };
        turn.refresh(at, view);
        turn
    }

    /// The reducer's blocks for this turn are the ones the frame read.
    fn holds(&self, view: &TurnView<'_>) -> bool {
        self.raw_len == view.blocks.len()
            && view.blocks.last().map_or(0, |last| stamp(last)) == self.last_stamp
    }

    /// Read `view`, turn `turn` (from 0), again.
    fn refresh(&mut self, turn: usize, view: &TurnView<'_>) {
        self.raw_len = view.blocks.len();
        self.last_stamp = view.blocks.last().map_or(0, |last| stamp(last));
        self.message = view.message.map(ToString::to_string);
        self.done = view.done;
        self.steps = view.steps;
        self.added = view.added;
        self.removed = view.removed;
        self.elapsed_ms = view.elapsed_ms;
        self.problem = view.problem.is_some();
        self.saved = view.saved;
        let old = std::mem::take(&mut self.blocks);
        let blocks = &view.blocks;
        let mut entries: Vec<Entry> = Vec::with_capacity(blocks.len());
        // Reuse what the last frame held at this place if it is the same.
        let take = |at: usize, stamp: u64, make: &dyn Fn() -> Block| match old.get(at) {
            Some(kept) if kept.stamp == stamp => kept.clone(),
            _ => Entry {
                block: Arc::new(make()),
                stamp,
                calls: Vec::new(),
            },
        };
        // Three or more settled reads (or searches) in a row are one block:
        // this window redraws what it drew, so it folds the whole turn at
        // once, by the places the reducer's rule gives (`steps::fold_spans`).
        let spans = steps::fold_spans(blocks);
        let mut at = 0;
        // The place in `entries` where what the turn ran ends and what was
        // kept with it after its end begins.
        let mut body = None;
        let mut spans = spans.into_iter().peekable();
        while at < blocks.len() {
            if body.is_none() && at >= view.body {
                body = Some(entries.len());
            }
            if let Some(span) = spans.next_if(|span| span.start == at) {
                let mut hasher = DefaultHasher::new();
                5u8.hash(&mut hasher);
                blocks[span.clone()]
                    .iter()
                    .for_each(|member| stamp(member).hash(&mut hasher));
                let entry = take(entries.len(), hasher.finish(), &|| Block::Steps {
                    steps: blocks[span.clone()]
                        .iter()
                        .map(|member| (*member).clone())
                        .collect(),
                });
                entries.push(entry);
                at = span.end;
                continue;
            }
            let block = blocks[at];
            let entry = take(entries.len(), stamp(block), &|| block.clone());
            entries.push(entry);
            at += 1;
        }
        // Each call by the name the trace gives it: the `k`th of its id in
        // the turn is `nth` `k`, so an id given again is another call.
        for entry in &mut entries {
            entry.calls.clear();
        }
        let named: Vec<(usize, CallRef)> =
            steps_of(turn, entries.iter().map(|entry| &*entry.block))
                .into_iter()
                .filter_map(|(at, step, _)| match step {
                    StepRef::Call(call) => Some((at, call)),
                    StepRef::Block { .. } => None,
                })
                .collect();
        for (at, call) in named {
            entries[at].calls.push(call);
        }
        // Where the work ends is the reducer's rule, read from the blocks as
        // the frame holds them (a fold of reads is a step).
        let held: Vec<&Block> = entries.iter().map(|entry| &*entry.block).collect();
        let own = &held[..body.unwrap_or(held.len())];
        let (start, end) = (agent::turn::work_start(&held), agent::turn::work_end(own));
        self.work = start.min(end)..end;
        self.blocks = entries;
    }
}

/// A fingerprint of what the job links are read from (`agent::turn::job`): each
/// `bash`, `wait` and `stop` call by place, name, id and the size of its
/// result, which only grows from none to the whole of it. What a running call
/// has printed, and every other block, are not in it.
fn jobs_stamp(turns: &[FrameTurn]) -> u64 {
    let mut hasher = DefaultHasher::new();
    for turn in turns {
        for entry in &turn.blocks {
            let members: &[Block] = match &*entry.block {
                Block::Steps { steps } => steps,
                block @ Block::ToolCall { .. } => std::slice::from_ref(block),
                _ => &[],
            };
            for member in members {
                if let Block::ToolCall {
                    call_id,
                    name,
                    result,
                    ..
                } = member
                {
                    (call_id, name, result.as_ref().map(String::len)).hash(&mut hasher);
                }
            }
        }
        // Where a turn ends: the same calls in other turns are other steps.
        0xffu8.hash(&mut hasher);
    }
    hasher.finish()
}

/// A fingerprint of a block: what can change in it while a turn runs. A
/// streamed text is told by its length and its end (it only grows); a step
/// by its state, the size of its result and of what it has printed so far
/// (the pane shows that).
pub(super) fn stamp(block: &Block) -> u64 {
    let mut hasher = DefaultHasher::new();
    match block {
        Block::UserBar { text, .. } => (0u8, text).hash(&mut hasher),
        Block::Thinking { text, elapsed_ms } => (1u8, text.len(), elapsed_ms).hash(&mut hasher),
        Block::Text { text } => (2u8, text.len(), end_of(text)).hash(&mut hasher),
        Block::RejectedDraft { text, reason, .. } => (3u8, text.len(), reason).hash(&mut hasher),
        Block::ToolCall {
            call_id,
            status,
            result,
            progress,
            elapsed_ms,
            ..
        } => (
            4u8,
            call_id,
            matches!(status, ToolStatus::Running),
            matches!(status, ToolStatus::Error | ToolStatus::Held(_)),
            result.as_ref().map(String::len),
            progress.text.len(),
            progress.spent,
            elapsed_ms,
        )
            .hash(&mut hasher),
        Block::Steps { steps } => {
            5u8.hash(&mut hasher);
            for step in steps {
                stamp(step).hash(&mut hasher);
            }
        }
        Block::Stats {
            in_tok,
            out_tok,
            elapsed_ms,
            ..
        } => (6u8, in_tok, out_tok, elapsed_ms).hash(&mut hasher),
        Block::Cancelled { elapsed_ms } => (7u8, elapsed_ms).hash(&mut hasher),
        Block::Incomplete { ending } => (8u8, format!("{ending:?}")).hash(&mut hasher),
        Block::Failed { failure, message } => {
            (9u8, format!("{failure:?}"), message).hash(&mut hasher);
        }
        Block::AgentGone => 10u8.hash(&mut hasher),
        Block::System { text } => (11u8, text).hash(&mut hasher),
        Block::Error { text } => (12u8, text).hash(&mut hasher),
    }
    hasher.finish()
}

/// The last bytes of a text, cut on a char boundary.
fn end_of(text: &str) -> &str {
    let mut from = text.len().saturating_sub(24);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    &text[from..]
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use agent::AgentEvent;

    use super::*;
    use crate::conversation::Conversation;

    fn text(data: &str) -> AgentEvent {
        AgentEvent::TextDelta {
            data: data.to_string(),
        }
    }

    #[test]
    fn a_frame_after_an_event_shares_every_block_the_event_left_alone() {
        let mut conversation = Conversation::default();
        conversation.begin("q".to_string());
        conversation.apply(&text("One"));
        let mut frame = Frame::default();
        frame.sync(&conversation.turns());
        let first = frame.turns[0].blocks[0].block.clone();
        conversation.apply(&text(" two"));
        frame.sync(&conversation.turns());
        assert!(
            Arc::ptr_eq(&first, &frame.turns[0].blocks[0].block),
            "the message was not copied again"
        );
        assert!(matches!(
            &*frame.turns[0].blocks[1].block,
            Block::Text { text } if text == "One two"
        ));
    }

    /// The frame ties a `wait` to the `bash` step that started its job
    /// across turns, by the names the trace gives the steps, and reads
    /// again when a step settles.
    #[test]
    fn the_frame_ties_a_wait_to_the_run_that_started_its_job() {
        use agent::turn::job::JobLink;
        let start = |id: &str, name: &str, args: serde_json::Value| AgentEvent::ToolStart {
            name: name.to_string(),
            label: agent::ToolLabel {
                verb: name.to_string(),
                target: agent::model::LabelTarget::None,
            },
            args,
            call_id: id.to_string(),
        };
        let end = |id: &str, data: serde_json::Value| AgentEvent::ToolEnd {
            call_id: id.to_string(),
            result: serde_json::json!({ "code": "ok", "data": data }).to_string(),
            held: None,
        };
        let mut conversation = Conversation::default();
        conversation.begin("verify".to_string());
        conversation.apply(&start(
            "b1",
            "bash",
            serde_json::json!({ "command": "just verify", "background": true }),
        ));
        conversation.apply(&end("b1", serde_json::json!({ "job": 1, "output": "" })));
        conversation.apply(&text("Started."));
        conversation.apply(&AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        });
        conversation.apply(&AgentEvent::TurnIdle);
        // The wait is in the next turn, still running.
        conversation.begin("and?".to_string());
        conversation.apply(&start("w1", "wait", serde_json::json!({})));
        let mut frame = Frame::default();
        frame.sync(&conversation.turns());
        let run = CallRef::new(0, "b1");
        let wait = CallRef::new(1, "w1");
        assert_eq!(
            frame.jobs.of(&wait),
            Some(&JobLink::About {
                command: Some("just verify".to_string()),
                started_by: Some(run.clone()),
            }),
            "a step with no result yet is the nearest earlier job's"
        );
        assert_eq!(
            frame.jobs.of(&run),
            Some(&JobLink::Started {
                job: 1,
                waited_by: vec![wait.clone()]
            })
        );
        conversation.apply(&end(
            "w1",
            serde_json::json!({ "of_job": 1, "command": "just verify", "exit": 0, "output": "" }),
        ));
        frame.sync(&conversation.turns());
        assert_eq!(
            frame.jobs.of(&wait).and_then(|link| match link {
                JobLink::About { started_by, .. } => started_by.clone(),
                JobLink::Started { .. } => None,
            }),
            Some(run),
            "and still, once it settled"
        );
    }

    /// The job ties are read from calls and their results: a command that
    /// prints as it runs, which changes the frame on every sync, leaves them
    /// as they were, and a result that arrives does not.
    #[test]
    fn the_job_ties_are_read_again_for_a_result_and_not_for_a_line_printed() {
        let mut conversation = Conversation::default();
        conversation.begin("verify".to_string());
        conversation.apply(&AgentEvent::ToolStart {
            name: "bash".to_string(),
            label: agent::ToolLabel {
                verb: "Run".to_string(),
                target: agent::model::LabelTarget::None,
            },
            args: serde_json::json!({ "command": "just verify" }),
            call_id: "b1".to_string(),
        });
        let mut frame = Frame::default();
        frame.sync(&conversation.turns());
        let running = frame.jobs_stamp;
        assert!(running.is_some());
        conversation.apply(&AgentEvent::ToolProgress {
            call_id: "b1".to_string(),
            chunk: "Compiling\n".to_string(),
            spent: false,
        });
        frame.sync(&conversation.turns());
        assert_eq!(frame.jobs_stamp, running, "a printed line is not a tie");
        conversation.apply(&AgentEvent::ToolEnd {
            call_id: "b1".to_string(),
            result: serde_json::json!({ "code": "ok", "data": { "job": 1, "output": "" } })
                .to_string(),
            held: None,
        });
        frame.sync(&conversation.turns());
        assert_ne!(frame.jobs_stamp, running, "a result is");
        assert_eq!(
            frame.jobs.of(&CallRef::new(0, "b1")),
            Some(&job::JobLink::Started {
                job: 1,
                waited_by: Vec::new()
            })
        );
    }

    #[test]
    fn a_done_turn_is_not_read_again_and_the_frame_follows_a_clear() {
        let mut conversation = Conversation::default();
        conversation.begin("q".to_string());
        conversation.apply(&text("Done."));
        conversation.apply(&AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        });
        conversation.apply(&AgentEvent::TurnIdle);
        let mut frame = Frame::default();
        frame.sync(&conversation.turns());
        assert!(frame.turns[0].done);
        assert!(frame.turns[0].work.is_empty(), "no step, no work");
        conversation.apply(&AgentEvent::SessionCleared);
        frame.sync(&conversation.turns());
        assert!(frame.turns.is_empty());
    }

    #[test]
    fn a_command_printed_after_a_turn_is_not_the_work_and_not_a_step() {
        let mut conversation = Conversation::default();
        conversation.begin("q".to_string());
        for (id, name) in [("a", "read"), ("b", "bash"), ("c", "read")] {
            conversation.apply(&AgentEvent::ToolStart {
                name: name.to_string(),
                label: agent::ToolLabel {
                    verb: "Read".to_string(),
                    target: agent::model::LabelTarget::Path("a.rs".to_string()),
                },
                args: serde_json::json!({}),
                call_id: id.to_string(),
            });
            conversation.apply(&AgentEvent::ToolEnd {
                call_id: id.to_string(),
                result: "{\"code\":\"ok\",\"data\":{}}".to_string(),
                held: None,
            });
        }
        conversation.apply(&text("Done."));
        // The footer is written only when something was counted: with none,
        // the turn's end is all there is to tell its work from a `!cmd`.
        conversation.apply(&AgentEvent::Done {
            input_tokens: 0,
            output_tokens: 0,
        });
        conversation.apply(&AgentEvent::TurnIdle);
        conversation.push_blocks([Block::ToolCall {
            call_id: "local-command-1".to_string(),
            name: agent::turn::LOCAL_RUN.to_string(),
            label: agent::shell::local_run_label("git status"),
            args: serde_json::json!({ "value": "git status" }),
            status: ToolStatus::Done,
            result: Some(r#"{"code":"ok","summary":"clean"}"#.to_string()),
            progress: agent::turn::Progress::default(),
            elapsed_ms: Some(30),
        }]);
        let mut frame = Frame::default();
        frame.sync(&conversation.turns());
        let turn = &frame.turns[0];
        assert_eq!(turn.blocks.len(), 6, "message, three steps, answer, `!cmd`");
        assert_eq!(turn.work, 1..4, "the three steps alone");
        assert_eq!(turn.steps, 3, "the `!cmd` is not a step the turn took");
    }

    /// A turn read back from its record folds and says what it did as the
    /// turn did live: its steps, and its time (`app.md` §9.4, §13).
    #[test]
    fn a_recorded_turn_folds_to_the_facts_it_had_live() {
        use agent::model::Message;
        use std::time::{Duration, Instant};

        let step = |id: &str, name: &str| AgentEvent::ToolStart {
            name: name.to_string(),
            label: agent::ToolLabel {
                verb: "Run".to_string(),
                target: agent::model::LabelTarget::Path("a.rs".to_string()),
            },
            args: serde_json::json!({}),
            call_id: id.to_string(),
        };
        let mut scratch = agent::turn::Transcript::new();
        let t0 = Instant::now();
        scratch.set_clock_origin(
            t0,
            std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_764_431_089),
        );
        let mut at = t0;
        let said = |text: &str| agent::turn::UserMessage {
            text: text.to_string(),
            verb_len: None,
        };
        scratch.begin_at(Some(said("first")), at);
        scratch.apply_at(&text("One."), at);
        scratch.apply_at(&AgentEvent::TurnIdle, at);
        scratch.begin_at(Some(said("second")), at);
        // Alternating tools: no three of them fold into one row.
        for (n, name) in ["read", "bash", "read"].into_iter().enumerate() {
            let id = format!("c{n}");
            scratch.apply_at(&step(&id, name), at);
            at += Duration::from_millis(2_700);
            scratch.apply_at(
                &AgentEvent::ToolEnd {
                    call_id: id,
                    result: r#"{"code":"ok","data":{"lines":3}}"#.to_string(),
                    held: None,
                },
                at,
            );
        }
        scratch.apply_at(&text("Two."), at);
        scratch.apply_at(&AgentEvent::TurnIdle, at);
        let mut live = Frame::default();
        live.sync(&scratch.turns());
        let said_live = crate::views::transcript::turn::work_meta(&live.turns[1]);
        assert!(said_live.starts_with("3 steps"), "{said_live}");

        let recorded = agent::turn::trace::Recorded::of(&scratch, &["r1", "r2"]);
        let run = |message: Message, run: &str| message.stamped(Some(&Arc::from(run)), None);
        let messages = [
            run(Message::user("first"), "r1"),
            run(Message::assistant_text("One."), "r1"),
            run(Message::user("second"), "r2"),
            run(Message::assistant_text("Two."), "r2"),
        ];
        let mut back = Conversation::default();
        back.replay(crate::conversation::saved_turns(&messages), &recorded);
        let mut frame = Frame::default();
        frame.sync(&back.turns());
        assert!(!frame.turns[1].saved, "read back from its record");
        assert!(
            crate::views::transcript::plan::foldable_work(&frame, 1).is_some(),
            "a resumed session's last finished turn folds on load"
        );
        back.begin("third".to_string());
        frame.sync(&back.turns());
        assert_eq!(
            crate::views::transcript::turn::work_meta(&frame.turns[1]),
            said_live,
            "the facts it had live"
        );
        assert!(
            crate::views::transcript::plan::foldable_work(&frame, 1).is_some(),
            "three rows of work fold when another turn is the last too"
        );
    }

    #[test]
    fn a_block_that_lands_in_a_turn_that_is_over_is_read() {
        let mut conversation = Conversation::default();
        conversation.begin("q".to_string());
        conversation.apply(&text("Done."));
        conversation.apply(&AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        });
        conversation.apply(&AgentEvent::TurnIdle);
        let mut frame = Frame::default();
        frame.sync(&conversation.turns());
        let before = frame.turns[0].blocks.len();
        // An error that arrives after the turn went idle belongs to it.
        conversation.apply(&AgentEvent::Error {
            message: "late".to_string(),
            source: agent::AgentErrorSource::Run,
        });
        frame.sync(&conversation.turns());
        assert!(
            frame.turns[0].blocks.len() > before,
            "the late block is drawn"
        );
    }

    #[test]
    fn a_streamed_text_changes_its_stamp_and_a_settled_one_does_not() {
        let a = Block::Text {
            text: "ab".to_string(),
        };
        let b = Block::Text {
            text: "abc".to_string(),
        };
        assert_ne!(stamp(&a), stamp(&b));
        assert_eq!(stamp(&b), stamp(&b.clone()));
        let multibyte = Block::Text {
            text: "é".repeat(40),
        };
        let _ = stamp(&multibyte);
    }
}
