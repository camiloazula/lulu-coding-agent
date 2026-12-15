//! Saved turns replayed as the updates a live turn sends: words, runs and held calls.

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
        let run = agent::shell::ShellRun {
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
