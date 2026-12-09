//! Replaying a saved conversation to the client on `session/load`.
//!
//! ACP asks the agent to stream the reopened session's transcript as
//! `session/update` notifications before answering `session/load`, so the
//! editor can render it as if it had watched the turns happen. The mapping
//! is the one a live turn uses: user text as user chunks, assistant text and
//! thinking as agent chunks, each tool call as a call followed by the update
//! that carries its result: the step's words and size (a replay has no
//! timings), its diff or its failure's rows (`step::settled`).

use std::collections::HashMap;
use std::path::Path;

use agent::model::{Message, Part, Role};
use agent::present;
use agent::turn::saved;

use super::server::text_chunk;
use super::{
    step, terminal, translate, AcpState, Client, ConnectionTo, Result, SessionId, SessionUpdate,
    ToolCall, ToolCallStatus, ToolCallUpdate,
};

/// The updates that replay `messages`, in order, a diff's path made
/// absolute against `cwd`. Images are not replayed: the editor keeps its own
/// copy of what the user attached. `held` names the calls lulu held back
/// (`Recorded::held_calls`): the model's history cannot tell a guard's refusal
/// from a failed call, so a replay says what the live turn said.
///
/// A turn is read by `agent::turn::saved`: the user message is the words
/// typed, and each `!cmd` run saved into it is the call it was live, a step
/// of its own before the message and not part of it.
pub(super) fn history_updates(
    messages: &[Message],
    cwd: Option<&Path>,
    held: &HashMap<String, agent::Held>,
) -> Vec<SessionUpdate> {
    let mut out = Vec::new();
    // Each call's tool and label, by id, for the update that ends it.
    let mut calls: HashMap<&str, (&str, agent::ToolLabel)> = HashMap::new();
    let turns = saved::turns(messages);
    let before = turns
        .first()
        .map_or(messages.len(), |turn| turn.messages.start);
    replay_steps(&messages[..before], cwd, held, &mut calls, &mut out);
    let mut shells = 0;
    for turn in &turns {
        for run in &turn.runs {
            shells += 1;
            out.extend(terminal::replayed_run(
                format!("lulu-saved-shell-{shells}"),
                run,
                cwd,
            ));
        }
        if !turn.said.trim().is_empty() {
            out.push(SessionUpdate::UserMessageChunk(text_chunk(
                turn.said.clone(),
            )));
        }
        // What follows the message that began the turn: the model's words and
        // steps, and the results it was given.
        let rest = turn.messages.start + 1..turn.messages.end;
        replay_steps(&messages[rest], cwd, held, &mut calls, &mut out);
    }
    out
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
                    out.push(SessionUpdate::ToolCall(
                        ToolCall::new(id.clone(), label.text())
                            .kind(translate::tool_kind(name))
                            .status(ToolCallStatus::InProgress)
                            .raw_input(args.clone()),
                    ));
                    calls.insert(id.as_str(), (name.as_str(), label));
                }
                (Role::User, Part::Thinking { .. } | Part::ToolCall { .. })
                | (Role::Assistant, Part::ToolResult { .. }) => {}
            }
        }
    }
}

impl AcpState {
    /// Send the reopened session's transcript to the client. Its diffs'
    /// paths are made absolute against `saved_cwd`, the folder the session ran
    /// in, when it is known; else against the active one.
    pub(super) fn replay_history(
        &self,
        cx: &ConnectionTo<Client>,
        sid: &SessionId,
        messages: &[Message],
        saved_cwd: Option<&Path>,
        held: &HashMap<String, agent::Held>,
    ) -> Result<()> {
        let cwd = saved_cwd
            .map(Path::to_path_buf)
            .or_else(|| self.active_cwd());
        // What the editor is about to see is the words of each turn: say so
        // first, as a message (an editor folds a thought), so it does not join
        // the last answer. A session reopened empty has nothing to say.
        if !messages.is_empty() {
            self.chunk(
                cx,
                sid,
                SessionUpdate::AgentMessageChunk(text_chunk(present::SAVED_KEEPS.to_string())),
            )?;
        }
        for update in history_updates(messages, cwd.as_deref(), held) {
            self.chunk(cx, sid, update)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::ToolKind;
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
        let updates = history_updates(&messages, None, &HashMap::new());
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
        assert_eq!(kinds, ["user", "thought", "call", "result", "agent"]);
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
                    run("ls src", agent::turn::ToolStatus::Done, "a.rs"),
                    run("make", agent::turn::ToolStatus::Error, "exit 2: no rule"),
                ],
            ),
            Message::assistant_text("One file."),
        ];
        let updates = history_updates(&messages, None, &HashMap::new());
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
            ["call", "result", "call", "result", "user", "agent"],
            "a step for each run, then the words"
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
                        content: refusal.into(),
                    },
                ],
            ),
        ];
        let held = HashMap::from([("held".to_string(), agent::Held::Repeated)]);
        let ends: HashMap<String, _> = history_updates(&messages, None, &held)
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
