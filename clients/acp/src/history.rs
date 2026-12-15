//! Replaying a saved conversation to the client on `session/load`.
//!
//! ACP asks the agent to stream the reopened session's transcript as
//! `session/update` notifications before answering `session/load`, so the
//! editor can render it as if it had watched the turns happen. A turn is
//! read by `agent::turn::saved_turn`, and put back as every frontend puts one
//! back (`Transcript::replay_turn`): from the session's record of what it
//! did where it has one, else your words and the answer. Each `!cmd` run
//! saved into the message comes first, as the call it was live.
//!
//! A recorded turn is said the way it was live (`turn::Wire`, the mapping a
//! live turn's blocks go through): your message, its thoughts, the text
//! before each call, each call as a `tool_call` and the `tool_call_update`
//! that ends it (the step's words and meta, with the time the record kept,
//! its failure's rows or its summary; a diff the record did not keep is no
//! diff), the answer, the footer or the problem. A turn without a record is
//! your words, the model's own history between (its calls, where an old
//! transcript kept them) and the answer, and a run of such turns is said to
//! be one (`present::UNRECORDED`), as the TUI and the app say it.
//!
//! What a replay names is its own: every chunk's message and every recorded
//! call's id are `lulu-saved-<run>-…`, from the turn's run, so they are the
//! same at each load and never an id a live turn gives out.

use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use agent::model::{Message, Part, Role};
use agent::present;
use agent::turn::trace::Recorded;
use agent::turn::{saved, Block, ToolStatus, Transcript, UnfinishedStep};

use super::server::text_chunk;
use super::turn::{agent_gone_problem, call_start, Wire};
use super::{
    step, terminal, AcpState, Client, ConnectionTo, Result, SessionId, SessionUpdate,
    ToolCallStatus, ToolCallUpdate,
};

/// The updates that replay `messages`, in order, a diff's path made
/// absolute against `cwd`. `recorded` is the session's record of what its
/// turns did. Images are not replayed: the editor keeps its own copy of what
/// the user attached.
pub(super) fn history_updates(
    messages: &[Message],
    cwd: Option<&Path>,
    recorded: &Recorded,
) -> Vec<SessionUpdate> {
    let mut out = Vec::new();
    // The model's history cannot tell a guard's refusal from a failed call:
    // the record names the calls lulu held back, for a turn read from the
    // words.
    let held = recorded.held_calls();
    // Each call's tool and label, by id, for the update that ends it.
    let mut calls: HashMap<&str, (&str, agent::ToolLabel)> = HashMap::new();
    let turns = saved::turns(messages);
    let before = turns
        .first()
        .map_or(messages.len(), |turn| turn.messages.start);
    let mut said = Vec::new();
    replay_steps(&messages[..before], cwd, &held, &mut calls, &mut said);
    out.extend(named(said, "lulu-saved-start"));
    let mut transcript = Transcript::new();
    // Whether the turn before was read from the words alone.
    let mut unrecorded = false;
    for (at, turn) in turns.iter().enumerate() {
        for run in &turn.runs {
            out.extend(terminal::replayed_run(
                format!("lulu-saved-shell-{}", run.n),
                run,
                cwd,
            ));
        }
        let prefix = match &turn.run {
            Some(run) => format!("lulu-saved-{run}"),
            None => format!("lulu-saved-turn-{}", at + 1),
        };
        let recorded = transcript.replay_turn(
            turn.said.clone(),
            turn.answer.clone(),
            turn.run.as_deref(),
            recorded,
        );
        let blocks = transcript.take_pending();
        let mut said = Vec::new();
        if recorded {
            said = recorded_turn(blocks, &prefix, cwd);
        } else {
            // Over a run of turns read from the words, once.
            if !unrecorded {
                said.push(SessionUpdate::AgentMessageChunk(text_chunk(
                    present::UNRECORDED,
                )));
            }
            if !turn.said.trim().is_empty() {
                said.push(SessionUpdate::UserMessageChunk(text_chunk(
                    turn.said.clone(),
                )));
            }
            // What follows the message that began the turn: the model's
            // words and steps, and the results it was given.
            let rest = turn.messages.start + 1..turn.messages.end;
            replay_steps(&messages[rest], cwd, &held, &mut calls, &mut said);
        }
        unrecorded = !recorded;
        out.extend(named(said, &prefix));
    }
    out
}

/// `updates` with each chunk named as a message of its own under `prefix`:
/// your message `<prefix>-you`, the others `<prefix>-<n>` in order.
fn named(updates: Vec<SessionUpdate>, prefix: &str) -> Vec<SessionUpdate> {
    let mut n = 0;
    updates
        .into_iter()
        .map(|mut update| {
            let (chunk, you) = match &mut update {
                SessionUpdate::UserMessageChunk(chunk) => (chunk, true),
                SessionUpdate::AgentMessageChunk(chunk)
                | SessionUpdate::AgentThoughtChunk(chunk) => (chunk, false),
                _ => return update,
            };
            chunk.message_id = Some(if you {
                format!("{prefix}-you").into()
            } else {
                n += 1;
                format!("{prefix}-{n}").into()
            });
            update
        })
        .collect()
}

/// The updates of a turn read back from its record, `blocks` its blocks:
/// what a live turn sent of them, each call announced and ended in its place.
/// Its calls are named `<prefix>-call-<n>`: a model's own ids repeat across
/// turns (`call_0`), and a replay's must not.
fn recorded_turn(mut blocks: Vec<Block>, prefix: &str, cwd: Option<&Path>) -> Vec<SessionUpdate> {
    narration_as_thought(&mut blocks);
    let mut wire = Wire::new(Instant::now());
    let mut out = Vec::new();
    let mut segment = Vec::new();
    let mut calls = 0;
    let mut call = |mut block: Block, wire: &mut Wire, out: &mut Vec<SessionUpdate>| {
        let Block::ToolCall {
            call_id,
            name,
            label,
            args,
            status,
            result,
            ..
        } = &mut block
        else {
            return;
        };
        // A turn is recorded once it ended, its steps settled; one that reads
        // as running still ends, as a live turn's left running does.
        if *status == ToolStatus::Running {
            *status = ToolStatus::Error;
            *result = Some(present::unfinished_step(UnfinishedStep::Stopped.words()));
        }
        calls += 1;
        *call_id = format!("{prefix}-call-{calls}");
        out.push(SessionUpdate::ToolCall(call_start(
            call_id,
            name,
            label,
            args,
            ToolCallStatus::InProgress,
        )));
        out.extend(wire.updates(vec![block], cwd));
    };
    for block in blocks {
        // What a live turn sent when it came: the text and thoughts before
        // a call, then the call.
        if matches!(
            block,
            Block::UserBar { .. }
                | Block::ToolCall { .. }
                | Block::Steps { .. }
                | Block::Failed { .. }
                | Block::AgentGone
        ) {
            out.extend(wire.updates(std::mem::take(&mut segment), cwd));
        }
        match block {
            Block::UserBar { text, .. } => {
                if !text.trim().is_empty() {
                    out.push(SessionUpdate::UserMessageChunk(text_chunk(text)));
                }
            }
            Block::ToolCall { .. } => call(block, &mut wire, &mut out),
            Block::Steps { steps } => {
                for step in steps {
                    call(step, &mut wire, &mut out);
                }
            }
            // The problem a live turn's terminal event said.
            Block::Failed { failure, message } => {
                out.push(SessionUpdate::AgentMessageChunk(text_chunk(
                    present::TurnProblem::of_failure(failure).text(&message, true),
                )));
            }
            Block::AgentGone => out.push(agent_gone_problem()),
            other => segment.push(other),
        }
    }
    out.extend(wire.updates(segment, cwd));
    out
}

/// A turn that stopped before it finished said what it would do, never an
/// answer: the text after its last step, which a live turn sent as a
/// thought (`Transcript::take_narration`), is a thought here too.
fn narration_as_thought(blocks: &mut [Block]) {
    let Some(incomplete) = blocks
        .iter()
        .rposition(|block| matches!(block, Block::Incomplete { .. }))
    else {
        return;
    };
    let after_steps = blocks[..incomplete]
        .iter()
        .rposition(|block| matches!(block, Block::ToolCall { .. } | Block::Steps { .. }))
        .map_or(0, |at| at + 1);
    for block in &mut blocks[after_steps..incomplete] {
        if let Block::Text { text } = block {
            *block = Block::Thinking {
                text: std::mem::take(text),
                elapsed_ms: None,
            };
        }
    }
}

/// The updates of what the model did in `messages`: its words, thoughts and
/// calls, and the result of each call. What the person said is the turn's
/// ([`history_updates`]).
fn replay_steps<'a>(
    messages: &'a [Message],
    cwd: Option<&Path>,
    held: &HashMap<String, agent::Held>,
    calls: &mut HashMap<&'a str, (&'a str, agent::ToolLabel)>,
    out: &mut Vec<SessionUpdate>,
) {
    for message in messages {
        for part in &message.parts {
            match (&message.role, part) {
                (Role::System, _) | (Role::User, Part::Text { .. }) | (_, Part::Image { .. }) => {}
                (Role::User, Part::ToolResult { call_id, content }) => {
                    let kind = held.get(call_id.as_str()).copied();
                    let fields = match calls.get(call_id.as_str()) {
                        Some((name, label)) => step::settled(name, label, content, kind, None, cwd),
                        None => step::unstarted(content, kind),
                    };
                    out.push(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                        call_id.clone(),
                        fields,
                    )));
                }
                (Role::Assistant, Part::Text { content }) => {
                    out.push(SessionUpdate::AgentMessageChunk(text_chunk(
                        content.to_string(),
                    )));
                }
                (Role::Assistant, Part::Thinking { content, .. }) => {
                    out.push(SessionUpdate::AgentThoughtChunk(text_chunk(
                        content.to_string(),
                    )));
                }
                (Role::Assistant, Part::ToolCall { id, name, args }) => {
                    // Only the name is kept: a canonical tool's own label,
                    // else the name made readable.
                    let label = agent::capabilities_core::tool_label(name, args);
                    out.push(SessionUpdate::ToolCall(call_start(
                        id,
                        name,
                        &label,
                        args,
                        ToolCallStatus::InProgress,
                    )));
                    calls.insert(id.as_str(), (name.as_str(), label));
                }
                (Role::User, Part::Thinking { .. } | Part::ToolCall { .. })
                | (Role::Assistant, Part::ToolResult { .. }) => {}
            }
        }
    }
}

impl AcpState {
    /// Send the reopened session's transcript to the client, its turns as
    /// `recorded` keeps what they did. Its diffs' paths are made absolute
    /// against `saved_cwd`, the folder the session ran in, when it is known;
    /// else against the active one.
    pub(super) fn replay_history(
        &self,
        cx: &ConnectionTo<Client>,
        session_id: &SessionId,
        messages: &[Message],
        saved_cwd: Option<&Path>,
        recorded: &Recorded,
    ) -> Result<()> {
        let cwd = saved_cwd
            .map(Path::to_path_buf)
            .or_else(|| self.active_cwd());
        for update in history_updates(messages, cwd.as_deref(), recorded) {
            self.chunk(cx, session_id, update)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod recorded;
