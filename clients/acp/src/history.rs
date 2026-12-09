//! Replaying a saved conversation to the client on `session/load`.
//!
//! ACP asks the agent to stream the reopened session's transcript as
//! `session/update` notifications before answering `session/load`, so the
//! editor can render it as if it had watched the turns happen. A turn is
//! read by `agent::turn::saved`, and put back as every frontend puts one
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
use agent::turn::{saved, Block, ToolStatus, Transcript, Unfinished};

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
            *result = Some(present::unfinished_step(Unfinished::Stopped.words()));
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
                    present::Problem::of_failure(failure).text(&message, true),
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
        sid: &SessionId,
        messages: &[Message],
        saved_cwd: Option<&Path>,
        recorded: &Recorded,
    ) -> Result<()> {
        let cwd = saved_cwd
            .map(Path::to_path_buf)
            .or_else(|| self.active_cwd());
        for update in history_updates(messages, cwd.as_deref(), recorded) {
            self.chunk(cx, sid, update)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::ToolKind;
    use super::recorded::{apply, done, read_call, texts};
    use super::*;
    use serde_json::json;

    #[test]
    fn a_saved_turn_replays_as_the_updates_a_live_turn_sends() {
        let messages = vec![
            Message::system("be brief"),
            Message::user("what does add return?"),
            Message::new(
                Role::Assistant,
                vec![
                    Part::Thinking {
                        content: "look first".into(),
                        signature: String::new(),
                    },
                    Part::ToolCall {
                        id: "call_1".into(),
                        name: "read".into(),
                        args: json!({ "path": "src/lib.rs" }),
                    },
                ],
            ),
            Message::new(
                Role::User,
                vec![Part::ToolResult {
                    call_id: "call_1".into(),
                    content: "{\"summary\":\"FILE src/lib.rs\"}".into(),
                }],
            ),
            Message::new(
                Role::Assistant,
                vec![Part::Text {
                    content: "42".into(),
                }],
            ),
        ];
        let updates = history_updates(&messages, None, &Recorded::default());
        let titles: Vec<&str> = updates
            .iter()
            .filter_map(|update| match update {
                SessionUpdate::ToolCall(call) => Some(call.title.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(titles, ["Read src/lib.rs"], "the step's words, not `read`");
        let kinds: Vec<&str> = updates
            .iter()
            .map(|update| match update {
                SessionUpdate::UserMessageChunk(_) => "user",
                SessionUpdate::AgentThoughtChunk(_) => "thought",
                SessionUpdate::ToolCall(_) => "call",
                SessionUpdate::ToolCallUpdate(_) => "result",
                SessionUpdate::AgentMessageChunk(_) => "agent",
                _ => "other",
            })
            .collect();
        // A turn with no record is the words and the model's own history,
        // under the notice that says so.
        assert_eq!(
            kinds,
            ["agent", "user", "thought", "call", "result", "agent"]
        );
        assert_eq!(
            texts(&updates)[0],
            ("agent", present::UNRECORDED.to_string())
        );
    }

    /// A `!cmd` saved into a message is a call of its own before the message,
    /// as the editor saw it live, and no part of what the user said.
    #[test]
    fn a_saved_run_replays_as_a_call_before_the_words_it_went_with() {
        let run = |command: &str, status, output: &str| {
            let run = agent::shell::Run {
                block: agent::shell::local_tool_block(
                    agent::turn::LOCAL_RUN,
                    json!({ "value": command }),
                    status,
                    output,
                    None,
                ),
                during_turn: false,
                printed: false,
            };
            Part::Text {
                content: run.for_model(1_000).into(),
            }
        };
        let messages = vec![
            Message::new(
                Role::User,
                vec![
                    Part::Text {
                        content: "what is in src?".into(),
                    },
                    run("ls src", ToolStatus::Done, "a.rs"),
                    run("make", ToolStatus::Error, "exit 2: no rule"),
                ],
            ),
            Message::assistant_text("One file."),
        ];
        let updates = history_updates(&messages, None, &Recorded::default());
        let said: Vec<String> = updates
            .iter()
            .filter_map(|update| match update {
                SessionUpdate::UserMessageChunk(chunk) => Some(format!("{:?}", chunk.content)),
                _ => None,
            })
            .collect();
        assert_eq!(said.len(), 1, "one message: {said:?}");
        assert!(said[0].contains("what is in src?"), "{said:?}");
        assert!(!said[0].contains("shell command"), "{said:?}");
        let kinds: Vec<&str> = updates
            .iter()
            .map(|update| match update {
                SessionUpdate::UserMessageChunk(_) => "user",
                SessionUpdate::ToolCall(_) => "call",
                SessionUpdate::ToolCallUpdate(_) => "result",
                SessionUpdate::AgentMessageChunk(_) => "agent",
                _ => "other",
            })
            .collect();
        assert_eq!(
            kinds,
            ["call", "result", "call", "result", "agent", "user", "agent"],
            "a step for each run, then the turn"
        );
        let calls: Vec<(&str, ToolKind)> = updates
            .iter()
            .filter_map(|update| match update {
                SessionUpdate::ToolCall(call) => Some((call.title.as_str(), call.kind)),
                _ => None,
            })
            .collect();
        assert_eq!(
            calls,
            [
                ("Run ls src", ToolKind::Execute),
                ("Run make", ToolKind::Execute)
            ]
        );
        let ends: Vec<Option<ToolCallStatus>> = updates
            .iter()
            .filter_map(|update| match update {
                SessionUpdate::ToolCallUpdate(update) => Some(update.fields.status),
                _ => None,
            })
            .collect();
        assert_eq!(
            ends,
            [
                Some(ToolCallStatus::Completed),
                Some(ToolCallStatus::Failed)
            ]
        );
        let ids: std::collections::HashSet<String> = updates
            .iter()
            .filter_map(|update| match update {
                SessionUpdate::ToolCall(call) => Some(call.tool_call_id.0.to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(ids.len(), 2, "each run is its own call");
    }

    /// The model's history cannot tell a guard's refusal from a failed call;
    /// the record can, and a replay says what the live turn said: completed,
    /// `held by lulu`, lulu's notice, no raw output.
    #[test]
    fn a_held_call_replays_as_the_live_turn_showed_it() {
        let refusal = agent::capabilities_core::error_envelope("repeated call: not run again");
        let messages = vec![
            Message::new(
                Role::Assistant,
                vec![
                    Part::ToolCall {
                        id: "held".into(),
                        name: "read".into(),
                        args: json!({ "path": "a.rs" }),
                    },
                    Part::ToolCall {
                        id: "failed".into(),
                        name: "read".into(),
                        args: json!({ "path": "b.rs" }),
                    },
                ],
            ),
            Message::new(
                Role::User,
                vec![
                    Part::ToolResult {
                        call_id: "held".into(),
                        content: refusal.clone().into(),
                    },
                    Part::ToolResult {
                        call_id: "failed".into(),
                        content: refusal.clone().into(),
                    },
                ],
            ),
        ];
        // The record of that turn names the first call held back.
        let mut live = Transcript::new();
        live.begin(Some(agent::turn::UserMessage {
            text: "read them".to_string(),
            verb_len: None,
        }));
        for (id, path, held) in [
            ("held", "a.rs", Some(agent::Held::Repeated)),
            ("failed", "b.rs", None),
        ] {
            apply(&mut live, read_call(id, path, &refusal, held));
        }
        apply(&mut live, done("Done."));
        let recorded = Recorded::of(&live, &["r1"]);
        // The transcript names no run: the turn is read from the words.
        let ends: HashMap<String, _> = history_updates(&messages, None, &recorded)
            .into_iter()
            .filter_map(|update| match update {
                SessionUpdate::ToolCallUpdate(update) => {
                    Some((update.tool_call_id.0.to_string(), update.fields))
                }
                _ => None,
            })
            .collect();
        let held_end = &ends["held"];
        assert_eq!(held_end.status, Some(ToolCallStatus::Completed));
        assert_eq!(held_end.title.as_deref(), Some("Read a.rs · held by lulu"));
        assert!(held_end.raw_output.is_none());
        // The call the record does not name as held stays the failure it was.
        assert_eq!(ends["failed"].status, Some(ToolCallStatus::Failed));
    }
}

#[cfg(test)]
mod recorded {
    use super::*;
    use agent::turn::UserMessage;
    use agent::AgentEvent;
    use serde_json::json;

    pub(super) fn apply(turn: &mut Transcript, events: Vec<AgentEvent>) {
        for event in &events {
            turn.apply(event);
        }
    }

    /// The events of a `read` of `path` as call `id`, ending with `result`.
    pub(super) fn read_call(
        id: &str,
        path: &str,
        result: &str,
        held: Option<agent::Held>,
    ) -> Vec<AgentEvent> {
        let args = json!({ "path": path });
        vec![
            AgentEvent::ToolStart {
                label: agent::capabilities_core::tool_label("read", &args),
                name: "read".to_string(),
                args,
                call_id: id.to_string(),
            },
            AgentEvent::ToolEnd {
                call_id: id.to_string(),
                result: result.to_string(),
                held,
            },
        ]
    }

    /// The events that answer `answer` and end the turn.
    pub(super) fn done(answer: &str) -> Vec<AgentEvent> {
        vec![
            AgentEvent::TextDelta {
                data: answer.to_string(),
            },
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ]
    }

    /// Each update as `(kind, text)`: a chunk's text, a call's title, an
    /// end's status and title.
    pub(super) fn texts(updates: &[SessionUpdate]) -> Vec<(&'static str, String)> {
        let text_of = |chunk: &agent_client_protocol::schema::v1::ContentChunk| match &chunk.content
        {
            super::super::ContentBlock::Text(text) => text.text.clone(),
            _ => String::new(),
        };
        updates
            .iter()
            .map(|update| match update {
                SessionUpdate::UserMessageChunk(chunk) => ("user", text_of(chunk)),
                SessionUpdate::AgentMessageChunk(chunk) => ("agent", text_of(chunk)),
                SessionUpdate::AgentThoughtChunk(chunk) => ("thought", text_of(chunk)),
                SessionUpdate::ToolCall(call) => ("call", call.title.clone()),
                SessionUpdate::ToolCallUpdate(update) => (
                    "result",
                    format!(
                        "{:?} {}",
                        update.fields.status,
                        update.fields.title.as_deref().unwrap_or_default()
                    ),
                ),
                _ => ("other", String::new()),
            })
            .collect()
    }

    fn message(role: Role, text: &str, run: &str) -> Message {
        let mut message = Message::new(
            role,
            vec![Part::Text {
                content: text.into(),
            }],
        );
        message.run_id = Some(run.into());
        message
    }

    /// Two turns as they ran and as the transcript saved them: the words and
    /// the answers, each message under its turn's run. The model gave a call
    /// of each the same id, `call_0`.
    fn two_turns() -> (Vec<Message>, Recorded) {
        let ok =
            json!({ "code": "ok", "summary": "FILE a.rs", "data": { "lines": 3 } }).to_string();
        let missing = json!({ "code": "error", "error": "no such file" }).to_string();
        let refusal = agent::capabilities_core::error_envelope("repeated call: not run again");
        let mut live = Transcript::new();
        live.begin(Some(UserMessage {
            text: "what does add return?".to_string(),
            verb_len: None,
        }));
        apply(
            &mut live,
            vec![
                AgentEvent::ThinkingDelta {
                    data: "look first".to_string(),
                },
                AgentEvent::TextDelta {
                    data: "Let me read it.".to_string(),
                },
            ],
        );
        apply(&mut live, read_call("call_0", "a.rs", &ok, None));
        apply(&mut live, read_call("call_1", "b.rs", &missing, None));
        apply(&mut live, done("42"));
        live.begin(Some(UserMessage {
            text: "and again?".to_string(),
            verb_len: None,
        }));
        apply(
            &mut live,
            read_call("call_0", "a.rs", &refusal, Some(agent::Held::Repeated)),
        );
        apply(&mut live, done("Still 42."));
        let messages = vec![
            message(Role::User, "what does add return?", "r1"),
            message(Role::Assistant, "42", "r1"),
            message(Role::User, "and again?", "r2"),
            message(Role::Assistant, "Still 42.", "r2"),
        ];
        (messages, Recorded::of(&live, &["r1", "r2"]))
    }

    /// A recorded turn replays as it ran live: your message, the thought,
    /// the text before the calls, each call announced and ended in its place
    /// with the status it ended with, the answer and the footer. Its calls
    /// have ids of the replay's own, unique where the model's repeat.
    #[test]
    fn a_recorded_turn_replays_its_steps_as_calls_in_order() {
        let (messages, recorded) = two_turns();
        let updates = history_updates(&messages, Some(Path::new("/work")), &recorded);
        let shown = texts(&updates);
        let kinds: Vec<&str> = shown.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(
            kinds,
            [
                "user", "thought", "agent", "call", "result", "call", "result", "agent", "thought",
                "user", "call", "result", "agent", "thought",
            ],
            "{shown:#?}"
        );
        assert_eq!(shown[0].1, "what does add return?");
        assert_eq!(shown[1].1, "look first");
        assert_eq!(shown[2].1, "Let me read it.");
        assert_eq!(shown[3].1, "Read a.rs");
        assert_eq!(shown[5].1, "Read b.rs");
        assert_eq!(shown[7].1, "42");
        assert!(
            shown[8].1.starts_with("2 steps · "),
            "the footer: {shown:?}"
        );
        assert_eq!(shown[12].1, "Still 42.");
        let ends: Vec<(String, Option<ToolCallStatus>, Option<String>)> = updates
            .iter()
            .filter_map(|update| match update {
                SessionUpdate::ToolCallUpdate(update) => Some((
                    update.tool_call_id.0.to_string(),
                    update.fields.status,
                    update.fields.title.clone(),
                )),
                _ => None,
            })
            .collect();
        let statuses: Vec<_> = ends.iter().map(|(_, status, _)| *status).collect();
        assert_eq!(
            statuses,
            [
                Some(ToolCallStatus::Completed),
                Some(ToolCallStatus::Failed),
                Some(ToolCallStatus::Completed)
            ]
        );
        // The held call says so, as it did live.
        assert_eq!(ends[2].2.as_deref(), Some("Read a.rs · held by lulu"));
        // Each call is announced in progress under the id its end names, and
        // no two calls share one, though the model's did.
        let starts: Vec<(String, Option<ToolCallStatus>)> = updates
            .iter()
            .filter_map(|update| match update {
                SessionUpdate::ToolCall(call) => {
                    Some((call.tool_call_id.0.to_string(), Some(call.status)))
                }
                _ => None,
            })
            .collect();
        let ids: Vec<&str> = starts.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "lulu-saved-r1-call-1",
                "lulu-saved-r1-call-2",
                "lulu-saved-r2-call-1"
            ]
        );
        assert!(starts
            .iter()
            .all(|(_, status)| *status == Some(ToolCallStatus::InProgress)));
        let end_ids: Vec<&str> = ends.iter().map(|(id, ..)| id.as_str()).collect();
        assert_eq!(end_ids, ids);
        // The same session loads with the same ids.
        let again = history_updates(&messages, Some(Path::new("/work")), &recorded);
        assert_eq!(again, updates);
    }

    /// Every chunk of a replay names its message, from its turn's run: your
    /// message `-you`, the others in order, each a message of its own.
    #[test]
    fn a_replays_chunks_name_their_messages_by_turn() {
        let (messages, recorded) = two_turns();
        let updates = history_updates(&messages, None, &recorded);
        let ids: Vec<String> = updates
            .iter()
            .filter_map(|update| match update {
                SessionUpdate::UserMessageChunk(chunk)
                | SessionUpdate::AgentMessageChunk(chunk)
                | SessionUpdate::AgentThoughtChunk(chunk) => Some(
                    chunk
                        .message_id
                        .as_ref()
                        .map(|id| id.0.to_string())
                        .unwrap_or_default(),
                ),
                _ => None,
            })
            .collect();
        assert_eq!(
            ids,
            [
                "lulu-saved-r1-you",
                "lulu-saved-r1-1",
                "lulu-saved-r1-2",
                "lulu-saved-r1-3",
                "lulu-saved-r1-4",
                "lulu-saved-r2-you",
                "lulu-saved-r2-1",
                "lulu-saved-r2-2",
            ]
        );
    }

    /// A recorded turn that stopped short says what it said live: its
    /// narration a thought, the problem a message, then the footer; a failed
    /// one the problem in the TUI's shape.
    #[test]
    fn a_recorded_turn_that_stopped_short_says_what_it_said_live() {
        let mut live = Transcript::new();
        live.begin(Some(UserMessage {
            text: "read the rest".to_string(),
            verb_len: None,
        }));
        let ending = agent::TurnIncomplete {
            reason: agent::IncompleteReason::Stalled,
            promised: "Let me read the rest:".to_string(),
            recovery_spent: false,
        };
        apply(
            &mut live,
            vec![
                AgentEvent::TextDelta {
                    data: "Let me read the rest:".to_string(),
                },
                AgentEvent::TurnIncomplete {
                    ending: ending.clone(),
                },
                AgentEvent::Done {
                    input_tokens: 1,
                    output_tokens: 1,
                },
                AgentEvent::TurnIdle,
            ],
        );
        live.begin(Some(UserMessage {
            text: "try once more".to_string(),
            verb_len: None,
        }));
        apply(
            &mut live,
            vec![
                AgentEvent::Error {
                    source: agent::AgentErrorSource::Run,
                    message: "Model unreachable".to_string(),
                },
                AgentEvent::TurnIdle,
            ],
        );
        let messages = vec![
            message(Role::User, "read the rest", "r1"),
            message(Role::User, "try once more", "r2"),
        ];
        let recorded = Recorded::of(&live, &["r1", "r2"]);
        let shown = texts(&history_updates(&messages, None, &recorded));
        let problem = present::Problem::incomplete(&ending).text(&ending.detail(), true);
        let failed = present::Problem::Failed.text("Model unreachable", true);
        let kinds: Vec<&str> = shown.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(
            kinds,
            ["user", "thought", "agent", "thought", "user", "agent"],
            "{shown:#?}"
        );
        assert_eq!(shown[1].1, "Let me read the rest:", "the narration");
        assert_eq!(shown[2].1, problem);
        assert_eq!(shown[5].1, failed);
    }

    /// Turns the record no longer holds, before turns it does, are the words
    /// under the notice that says so, once over the run; a saved `!cmd`
    /// stays a call of its own before the recorded turn's message.
    #[test]
    fn a_turn_without_a_record_is_its_words_beside_recorded_ones() {
        let (mut messages, recorded) = two_turns();
        let run = agent::shell::Run {
            block: agent::shell::local_tool_block(
                agent::turn::LOCAL_RUN,
                json!({ "value": "ls" }),
                ToolStatus::Done,
                "a.rs",
                None,
            ),
            during_turn: false,
            printed: false,
        };
        messages[2].parts.push(Part::Text {
            content: run.for_model(1_000).into(),
        });
        let mut older = vec![
            message(Role::User, "first?", "r0"),
            message(Role::Assistant, "One.", "r0"),
            Message::user("second?"),
            Message::assistant_text("Two."),
        ];
        older.extend(messages);
        let shown = texts(&history_updates(&older, None, &recorded));
        let kinds: Vec<&str> = shown.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(
            kinds[..6],
            ["agent", "user", "agent", "user", "agent", "user"],
            "{shown:#?}"
        );
        assert_eq!(shown[0].1, present::UNRECORDED);
        assert_eq!(
            shown
                .iter()
                .filter(|(_, text)| text == present::UNRECORDED)
                .count(),
            1,
            "once over the run"
        );
        let run_at = shown
            .iter()
            .position(|(kind, text)| *kind == "call" && text == "Run ls")
            .expect("the run is a call");
        assert_eq!(shown[run_at + 2], ("user", "and again?".to_string()));
        // A session with no turn says nothing.
        assert!(history_updates(&[], None, &recorded).is_empty());
    }
}
