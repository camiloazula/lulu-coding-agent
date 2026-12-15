//! Turns with a record replayed as calls, and the helpers the history tests share.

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
    let text_of = |chunk: &agent_client_protocol::schema::v1::ContentChunk| match &chunk.content {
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
    let ok = json!({ "code": "ok", "summary": "FILE a.rs", "data": { "lines": 3 } }).to_string();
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
    let problem = present::TurnProblem::incomplete(&ending).text(&ending.detail(), true);
    let failed = present::TurnProblem::Failed.text("Model unreachable", true);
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
    let run = agent::shell::ShellRun {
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
