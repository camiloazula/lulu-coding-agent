//! The ACP server driven over the wire.
//!
//! Every test here speaks JSON-RPC to the real handlers through an
//! in-memory duplex transport, with a scripted agent on the other side of
//! the op and event channels, so what an editor sends and receives is what
//! is tested: session creation, config options, a prompt whose tool call
//! needs the client's permission, a mention, a reopened session, and the
//! `/clear` that must keep a thread's id. The unit tests in `tests.rs` cover
//! the pieces; these cover the seams between them, where the bugs were.

use agent::ProviderName;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use agent::capabilities_core::SessionRule;
use agent::model::{Message, Part, Role};
use agent::AgentErrorSource;
use agent_client_protocol::schema::v1::{
    ClientCapabilities, CreateTerminalResponse, EmbeddedResource, EmbeddedResourceResource,
    InitializeRequest, KillTerminalResponse, ListSessionsRequest, LoadSessionRequest,
    NewSessionRequest, PromptRequest, ReleaseTerminalResponse, RequestPermissionOutcome,
    RequestPermissionRequest, RequestPermissionResponse, SelectedPermissionOutcome,
    SessionConfigOption, SetSessionConfigOptionRequest, SetSessionModeRequest, TerminalExitStatus,
    TextResourceContents, WaitForTerminalExitResponse,
};
use agent_client_protocol::{Channel, ConnectionTo};
use serde_json::json;
use tokio::sync::mpsc;

use super::server::serve_on;
use super::*;

/// The id the scripted agent reserves for a new session.
const RESERVED_ID: &str = "20260101-000000-proto-test-0000";
/// The id every later reservation gets.
const NEXT_RESERVED_ID: &str = "20260101-000000-proto-test-0001";

/// What the scripted agent saw, for the assertions.
#[derive(Default, Debug)]
struct Seen {
    chats: Vec<String>,
    /// `Cancel`s the agent was sent, in a turn or not.
    cancels: usize,
    approvals: Vec<ApprovalAnswer>,
    loaded: Vec<String>,
    /// The sessions the adapter reset (`ResetSession`), in order.
    resets: Vec<String>,
    /// Global boundaries (`NewSession`), which reset every session.
    global_resets: usize,
    /// Session ids the adapter reserved.
    reservations: usize,
    slashes: Vec<String>,
    /// The session id each `Chat` and `Slash` named, in order.
    chat_sessions: Vec<String>,
    slash_sessions: Vec<String>,
    /// The session id each `Retry` named, in order.
    retries: Vec<String>,
    /// Every `SetSessionSetting` as `session=name=value`, in order.
    settings: Vec<String>,
    /// The session id each `SlashCommands` listing named, in order.
    command_sessions: Vec<String>,
    /// `ReloadConfig`s: a new config the adapter handed the agent.
    config_reloads: usize,
    /// `RefreshConfig`s: a saved default the agent takes at its next idle
    /// boundary.
    refreshes: usize,
    /// `Cancel`s that came right after a denied approval, stopping the turn.
    stops_after_deny: usize,
    /// The words the agent's `LoadSession` replies with for a session, as
    /// for an archived one it takes out of the archive.
    restores: HashMap<String, String>,
}

/// A prompt the scripted agent answers with some text and then a run error.
const FAILING_PROMPT: &str = "fail the run";
const OUT_OF_MEMORY_PROMPT: &str = "run out of memory";

/// A prompt the scripted agent answers with three settled steps (a read, an
/// edit and a failing run, no approval asked) and a sentence.
const STEPS_PROMPT: &str = "read, edit, then fail a run";

/// A prompt the scripted agent answers with one `bash` step whose output was
/// clamped: its code is `truncated`, as the io tools report it.
const CLAMPED_RUN_PROMPT: &str = "run a command with a clamped output";

/// A prompt the scripted agent answers with one `read` the run held back (a
/// guard's refusal): the guard's text for the model, and the held marker on
/// its end.
const HELD_CALL_PROMPT: &str = "read the same file again";
/// The same refusal, whose end reaches ACP with no start before it.
const HELD_END_ONLY_PROMPT: &str = "a held end with no start";

/// The step [`CLAMPED_RUN_PROMPT`] runs: a command that succeeded, its output
/// clamped to a head and a tail.
fn clamped_bash_step() -> (&'static str, serde_json::Value, serde_json::Value) {
    (
        "bash",
        json!({ "command": "cargo build" }),
        json!({
            "code": "truncated",
            "summary": "exit=0: Compiling lulu",
            "data": {
                "exit": 0,
                "output": "Compiling lulu\n…[9000 chars omitted]…\nFinished",
                "truncated": true,
                "total_bytes": 90000,
            },
        }),
    )
}

/// The steps [`STEPS_PROMPT`] runs: tool, arguments, result.
fn scripted_steps() -> [(&'static str, serde_json::Value, serde_json::Value); 3] {
    [
        (
            "read",
            json!({ "path": "a.rs" }),
            json!({ "code": "ok", "summary": "FILE a.rs", "data": { "lines": 3 } }),
        ),
        (
            "edit",
            json!({ "path": "a.rs" }),
            json!({
                "code": "ok",
                "summary": "EDITED a.rs",
                "data": { "path": "a.rs", "before": "let a = 1;\n", "after": "let a = 2;\n" },
            }),
        ),
        (
            "bash",
            json!({ "command": "cargo test" }),
            json!({
                "code": "error",
                "error": "exit 101",
                "data": { "exit": 101, "output": "one\ntwo\nthree\nfour\n" },
            }),
        ),
    ]
}

/// A prompt the scripted agent answers, then compacts the history, inside
/// the turn, as the real agent's auto-compaction does.
const COMPACTING_PROMPT: &str = "answer, then compact";
/// A prompt at which the scripted agent compacts the saved conversation
/// inside the turn, before it answers, as a turn too large to send does.
const COMPACTING_IN_TURN_PROMPT: &str = "compact, then answer";
/// A prompt whose call is still running when the turn stops.
const STOPPED_MID_CALL_PROMPT: &str = "stop while it runs";
/// A prompt whose turn works until the agent is sent a `Cancel`.
const HELD_TURN_PROMPT: &str = "work until stopped";
/// A prompt whose call is announced by its permission request, and starts
/// [`SLOW_APPROVAL_WAIT`] later.
const SLOW_APPROVAL_PROMPT: &str = "ask, then start late";
const SLOW_APPROVAL_WAIT: Duration = Duration::from_millis(400);

/// How long a `<choice>_late` decision waits before the editor answers.
const LATE_ANSWER_WAIT: Duration = Duration::from_millis(400);

/// A prompt whose call starts before its permission request is raised.
const START_FIRST_PROMPT: &str = "start, then ask";

/// How the turn of [`LOST_END_PROMPTS`] ends when it ends incomplete.
fn lost_end_ending() -> agent::TurnIncomplete {
    agent::TurnIncomplete {
        reason: agent::IncompleteReason::Stalled,
        promised: "Let me read the rest:".to_string(),
        recovery_spent: false,
    }
}

/// Prompts whose call never ends: the turn finishes (`false`) or ends
/// incomplete (`true`) with it still running.
const LOST_END_PROMPTS: [(&str, bool); 2] = [
    ("finish with a call running", false),
    ("stall with a call running", true),
];

const CUT_PROMPT: &str = "the server cuts the prompt";

/// A prompt the scripted agent answers with a thinking cut-off in the middle.
const THINKING_CUT_PROMPT: &str = "the model thinks too long";
const THINKING_TOLD_PROMPT: &str = "the model thinks in a loop";

/// A prompt the scripted agent answers with a reply cut at the length limit and
/// continued, whose continuation is then stopped for thinking too long.
const CONTINUED_THEN_CUT_PROMPT: &str = "the continuation thinks too long";
/// The same, and the whole reply (the retry's text joined to the first part) is
/// then rejected by a gate.
/// The continuation opens with thinking, thinks again inside the stopped
/// stream, and is cut.
const CONTINUED_THOUGHTS_PROMPT: &str = "the continuation thinks before and during";
/// Text, a thought, more text, then a gate rejects all of it.
const TEXT_THOUGHT_TEXT_REJECTED_PROMPT: &str = "text, a thought, text, rejected";
const CONTINUED_THEN_CUT_VETOED_PROMPT: &str = "the continuation thinks too long and is vetoed";
/// The same, and the retry is cut off at the length limit again: the turn ends
/// incomplete.
const CONTINUED_THEN_CUT_INCOMPLETE_PROMPT: &str = "the continuation thinks too long and runs out";

/// A prompt the scripted agent answers with blank text, then a thought, then
/// the answer.
const BLANK_THEN_THOUGHT_PROMPT: &str = "the model starts with a blank line";

/// A prompt the scripted agent answers with a reply the run stopped for
/// repeating itself.
const REPEAT_CUT_PROMPT: &str = "the model repeats itself";

/// The same, and a gate then rejects what is left of the reply.
const REPEAT_CUT_REJECTED_PROMPT: &str = "the model repeats itself and is vetoed";

/// The same, and the run goes on with new text, no gate having rejected the
/// cut text (a stall nudge, say).
const REPEAT_CUT_THEN_TEXT_PROMPT: &str = "the model repeats itself and goes on";

/// A call a gate rewrites before the person is asked: the model's arguments,
/// then the question (it comes straight from the gate and overtakes the
/// rewrite, carrying the arguments that run), then the rewrite, then the end.
const REWRITE_THEN_ASK_PROMPT: &str = "a gate rewrites the call";

/// Text, then a notice the run raises before its gate (a silent prompt cut, an
/// in-turn compaction), then the gate rejects the text.
const NOTICE_THEN_REJECTED_PROMPTS: [(&str, &str); 2] = [
    ("the server cuts a draft", "cut"),
    ("compaction then a rejected draft", "compaction"),
];

/// The same, and a gate then rejects the cut text and the new text together.
const REPEAT_CUT_THEN_TEXT_REJECTED_PROMPT: &str =
    "the model repeats itself, goes on and is rejected";

/// The same, and the new response starts with a thought.
const REPEAT_CUT_THEN_THOUGHT_PROMPT: &str = "the model repeats itself and thinks";

/// A prompt whose turn thinks in pieces, says what it will do, reads, thinks
/// again and answers: each message its chunks carry an id of.
const MESSAGES_PROMPT: &str = "think, read, think and answer";

/// A prompt at which the scripted agent stops: its channels close.
const DYING_PROMPT: &str = "stop the agent";
/// A prompt whose agent dies with a call running.
const DYING_MID_CALL_PROMPT: &str = "stop the agent mid call";

/// A prompt at which the agent goes away with answer text, and a thought
/// behind it, still held back.
const DYING_WITH_HELD_TEXT_PROMPT: &str = "stop the agent with text held";
/// A prompt whose turn goes idle (no `Done`) with a call still running.
const IDLE_WITH_CALL_PROMPT: &str = "go idle with a call running";
/// A prompt whose turn goes idle while a permission request is open.
const IDLE_WHILE_ASKING_PROMPT: &str = "go idle while asking";

/// A prompt whose call is a compound command, which no session rule covers.
const COMPOUND_PROMPT: &str = "run two commands";

/// A prompt whose call the gate judged risky: its request carries the
/// findings and no session rule.
const RISKY_PROMPT: &str = "run a risky command";

/// Prompts the scripted agent answers with some narration and then ends the
/// turn incomplete, for that reason, and whether it was the second strike.
const INCOMPLETE_PROMPTS: [(&str, agent::IncompleteReason, bool); 3] = [
    ("stall", agent::IncompleteReason::Stalled, false),
    (
        "run out of tokens",
        agent::IncompleteReason::MaxTokens,
        false,
    ),
    ("stall again", agent::IncompleteReason::Stalled, true),
];

/// An agent that answers every op the way the real one would, and runs one
/// scripted turn per `Chat`: a `bash` call that needs approval, the tool's
/// result, a sentence, done. The permission decision it receives is what the
/// client answered, which is the round trip the tests are about.
///
/// It keeps each session's permission mode like the real agent: a change
/// applies to its session, `LoadSession`, `ResetSession` and `/clear` drop
/// the mode of the session they name, `NewSession` drops every session's,
/// and a session that chose nothing runs at `default_mode`. A session in
/// `bypass` runs the call without asking.
///
/// Its profile works the same way: each session lists one skill command,
/// `<profile>-skill`, for the profile it chose (`agents` until it does).
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn scripted_agent(
    mut op_rx: mpsc::Receiver<AgentOp>,
    event_tx: mpsc::Sender<AgentEvent>,
    default_mode: &'static str,
) -> Arc<StdMutex<Seen>> {
    let seen = Arc::new(StdMutex::new(Seen::default()));
    let record = seen.clone();
    tokio::spawn(async move {
        let mut modes: HashMap<String, String> = HashMap::new();
        let mut profiles: HashMap<String, String> = HashMap::new();
        while let Some(op) = op_rx.recv().await {
            match op {
                AgentOp::ReserveSessionId { reply, .. } => {
                    let id = {
                        let mut seen = record.lock().unwrap();
                        seen.reservations += 1;
                        match seen.reservations {
                            1 => RESERVED_ID.to_string(),
                            2 => NEXT_RESERVED_ID.to_string(),
                            // A store reserves a new id each time.
                            n => format!("{NEXT_RESERVED_ID}-{n}"),
                        }
                    };
                    let _ = reply.send(Ok(id));
                }
                AgentOp::LoadSession { session_id, reply } => {
                    modes.remove(&session_id);
                    profiles.remove(&session_id);
                    let restored = {
                        let mut seen = record.lock().unwrap();
                        seen.loaded.push(session_id.clone());
                        seen.restores.get(&session_id).cloned()
                    };
                    let _ = reply.send(Ok(restored));
                }
                AgentOp::ResetSession { session_id, reply } => {
                    modes.remove(&session_id);
                    profiles.remove(&session_id);
                    record.lock().unwrap().resets.push(session_id);
                    let _ = reply.send(());
                }
                AgentOp::NewSession => {
                    modes.clear();
                    profiles.clear();
                    record.lock().unwrap().global_resets += 1;
                }
                AgentOp::Cancel | AgentOp::CancelDenied => record.lock().unwrap().cancels += 1,
                AgentOp::SlashCommands { session_id, reply } => {
                    let profile = profiles.get(&session_id).map_or("agents", String::as_str);
                    let _ = reply.send(vec![
                        SlashCommandSpec::new("clear", "Clear the conversation"),
                        SlashCommandSpec::new("compact", "Compact the conversation"),
                        SlashCommandSpec::new(format!("{profile}-skill"), "A skill").model_turn(),
                        // A command of the terminal UI alone: an editor
                        // never lists it.
                        SlashCommandSpec::new("expand", "Open the last step in full").tui_only(),
                    ]);
                    record.lock().unwrap().command_sessions.push(session_id);
                }
                AgentOp::Slash {
                    session_id,
                    verb,
                    reply,
                    ..
                } => {
                    if verb == "clear" {
                        modes.remove(&session_id);
                        profiles.remove(&session_id);
                    }
                    // The real `/compact` sends its event, then its reply.
                    if verb == "compact" {
                        let _ = event_tx
                            .send(AgentEvent::Compacted {
                                before: 42,
                                after: 6,
                                in_turn: false,
                                summary: None,
                            })
                            .await;
                    }
                    {
                        let mut seen = record.lock().unwrap();
                        seen.slashes.push(verb.clone());
                        seen.slash_sessions.push(session_id);
                    }
                    let _ = reply.send(Ok(SlashOutcome::SysMsg(format!("{verb} done"))));
                }
                AgentOp::SetSessionSetting {
                    session_id,
                    name,
                    value,
                    reply,
                } => {
                    record
                        .lock()
                        .unwrap()
                        .settings
                        .push(format!("{session_id}={name}={value}"));
                    if name == "mode" {
                        modes.insert(session_id.clone(), value.clone());
                    } else if name == "profile" {
                        profiles.insert(session_id.clone(), value.clone());
                    }
                    let _ = event_tx
                        .send(AgentEvent::SessionSettingChanged {
                            session_id,
                            name,
                            value: value.clone(),
                            was: None,
                        })
                        .await;
                    let _ = reply.send(Ok(value));
                }
                AgentOp::SetModel { model, reply, .. } => {
                    let _ = reply.send(Ok(Some(model)));
                }
                AgentOp::RefreshConfig { .. } => {
                    record.lock().unwrap().refreshes += 1;
                }
                AgentOp::ReloadConfig { reply, .. } => {
                    record.lock().unwrap().config_reloads += 1;
                    let _ = reply.send(Ok(None));
                }
                AgentOp::Retry { session_id } => {
                    // The last question again: a turn that answers.
                    record.lock().unwrap().retries.push(session_id);
                    let _ = event_tx
                        .send(AgentEvent::TextDelta {
                            data: "Answered on the retry.".to_string(),
                        })
                        .await;
                    let _ = event_tx
                        .send(AgentEvent::Done {
                            input_tokens: 1,
                            output_tokens: 1,
                        })
                        .await;
                    let _ = event_tx.send(AgentEvent::TurnIdle).await;
                }
                AgentOp::Chat {
                    session_id, text, ..
                } => {
                    let fail = text == FAILING_PROMPT;
                    let out_of_memory = text == OUT_OF_MEMORY_PROMPT;
                    let steps = text == STEPS_PROMPT;
                    let clamped_run = text == CLAMPED_RUN_PROMPT;
                    let held_end_only = text == HELD_END_ONLY_PROMPT;
                    let held_call = text == HELD_CALL_PROMPT || held_end_only;
                    let dies = text == DYING_PROMPT;
                    let dies_mid_call = text == DYING_MID_CALL_PROMPT;
                    let dies_with_text = text == DYING_WITH_HELD_TEXT_PROMPT;
                    let idle_with_call = text == IDLE_WITH_CALL_PROMPT;
                    let idle_while_asking = text == IDLE_WHILE_ASKING_PROMPT;
                    let compacts = text == COMPACTING_PROMPT;
                    let compacts_in_turn = text == COMPACTING_IN_TURN_PROMPT;
                    let stops_mid_call = text == STOPPED_MID_CALL_PROMPT;
                    let held_turn = text == HELD_TURN_PROMPT;
                    let slow_approval = text == SLOW_APPROVAL_PROMPT;
                    let start_first = text == START_FIRST_PROMPT;
                    let lost_end = LOST_END_PROMPTS
                        .iter()
                        .find(|(prompt, _)| *prompt == text)
                        .map(|(_, incomplete)| *incomplete);
                    let cut = text == CUT_PROMPT;
                    let thinking_cut = text == THINKING_CUT_PROMPT;
                    let thinking_told = text == THINKING_TOLD_PROMPT;
                    let continued_then_cut = [
                        CONTINUED_THEN_CUT_PROMPT,
                        CONTINUED_THEN_CUT_VETOED_PROMPT,
                        CONTINUED_THEN_CUT_INCOMPLETE_PROMPT,
                    ]
                    .contains(&text.as_str());
                    let continued_thoughts = text == CONTINUED_THOUGHTS_PROMPT;
                    let text_thought_text = text == TEXT_THOUGHT_TEXT_REJECTED_PROMPT;
                    let continued_vetoed = text == CONTINUED_THEN_CUT_VETOED_PROMPT;
                    let continued_incomplete = text == CONTINUED_THEN_CUT_INCOMPLETE_PROMPT;
                    let blank_then_thought = text == BLANK_THEN_THOUGHT_PROMPT;
                    let repeat_cut = text == REPEAT_CUT_PROMPT;
                    let repeat_cut_rejected = text == REPEAT_CUT_REJECTED_PROMPT;
                    let repeat_cut_then_text = text == REPEAT_CUT_THEN_TEXT_PROMPT;
                    let rewrite_then_ask = text == REWRITE_THEN_ASK_PROMPT;
                    let repeat_cut_then_thought = text == REPEAT_CUT_THEN_THOUGHT_PROMPT;
                    let repeat_cut_then_text_rejected =
                        text == REPEAT_CUT_THEN_TEXT_REJECTED_PROMPT;
                    let notice_then_rejected = NOTICE_THEN_REJECTED_PROMPTS
                        .iter()
                        .find(|(prompt, _)| *prompt == text)
                        .map(|(_, which)| *which);
                    let risky = text == RISKY_PROMPT;
                    let messages = text == MESSAGES_PROMPT;
                    let command = if text == COMPOUND_PROMPT {
                        "echo hi && echo there"
                    } else if risky {
                        "rm -rf ~"
                    } else {
                        "echo hi"
                    };
                    let incomplete = INCOMPLETE_PROMPTS
                        .iter()
                        .find(|(prompt, ..)| *prompt == text)
                        .map(|(_, reason, spent)| (*reason, *spent));
                    let bypass =
                        modes.get(&session_id).map_or(default_mode, String::as_str) == "bypass";
                    {
                        let mut seen = record.lock().unwrap();
                        seen.chats.push(text);
                        seen.chat_sessions.push(session_id);
                    }
                    if dies {
                        return;
                    }
                    if dies_with_text {
                        for event in [
                            AgentEvent::TextDelta {
                                data: "A draft the gate may still reject.".to_string(),
                            },
                            AgentEvent::ThinkingDelta {
                                data: "held behind the text".to_string(),
                            },
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        return;
                    }
                    if idle_with_call {
                        let args = json!({ "command": "sleep 60" });
                        for event in [
                            AgentEvent::ToolStart {
                                label: agent::capabilities_core::tool_label("bash", &args),
                                name: "bash".to_string(),
                                args,
                                call_id: "call_idle".to_string(),
                            },
                            AgentEvent::TurnIdle,
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if idle_while_asking {
                        for event in [
                            AgentEvent::ApprovalRequest {
                                approval_id: 77,
                                tool_name: "bash".to_string(),
                                args: json!({ "command": "sleep 60" }),
                                label: agent::capabilities_core::tool_label(
                                    "bash",
                                    &json!({ "command": "sleep 60" }),
                                ),
                                call_id: "call_ask".to_string(),
                                session_rule: None,
                                findings: Vec::new(),
                            },
                            AgentEvent::TurnIdle,
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if dies_mid_call {
                        let args = json!({ "command": "sleep 60" });
                        let _ = event_tx
                            .send(AgentEvent::ToolStart {
                                label: agent::capabilities_core::tool_label("bash", &args),
                                name: "bash".to_string(),
                                args,
                                call_id: "call_8".to_string(),
                            })
                            .await;
                        return;
                    }
                    if messages {
                        let args = json!({ "path": "a.rs" });
                        let thought = |data: &str| AgentEvent::ThinkingDelta {
                            data: data.to_string(),
                        };
                        let said = |data: &str| AgentEvent::TextDelta {
                            data: data.to_string(),
                        };
                        for event in [
                            thought("Where "),
                            thought("is it?"),
                            said("Let me read it."),
                            AgentEvent::ToolStart {
                                label: agent::capabilities_core::tool_label("read", &args),
                                name: "read".to_string(),
                                args,
                                call_id: "call_m".to_string(),
                            },
                            AgentEvent::ToolEnd {
                                call_id: "call_m".to_string(),
                                result: json!({ "code": "ok", "summary": "FILE a.rs" }).to_string(),
                                held: None,
                            },
                            thought("There "),
                            thought("it is."),
                            said("It returns 42."),
                            AgentEvent::Done {
                                input_tokens: 1,
                                output_tokens: 1,
                            },
                            AgentEvent::TurnIdle,
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if repeat_cut_then_thought {
                        for event in [
                            AgentEvent::TextDelta {
                                data: "First.LOOP".to_string(),
                            },
                            AgentEvent::RepeatCut {
                                dropped: 600,
                                bytes: 4,
                            },
                            AgentEvent::ThinkingDelta {
                                data: "hmm".to_string(),
                            },
                            AgentEvent::TextDelta {
                                data: "Then.".to_string(),
                            },
                            AgentEvent::Done {
                                input_tokens: 1,
                                output_tokens: 1,
                            },
                            AgentEvent::TurnIdle,
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if rewrite_then_ask {
                        let model_args = json!({ "path": "a.txt" });
                        let run_args = json!({ "path": "docs/b.txt" });
                        for event in [
                            AgentEvent::ToolStart {
                                label: agent::capabilities_core::tool_label("read", &model_args),
                                name: "read".to_string(),
                                args: model_args,
                                call_id: "call_rw".to_string(),
                            },
                            AgentEvent::ApprovalRequest {
                                approval_id: 5,
                                tool_name: "read".to_string(),
                                label: agent::capabilities_core::tool_label("read", &run_args),
                                args: run_args.clone(),
                                call_id: "call_rw".to_string(),
                                session_rule: None,
                                findings: Vec::new(),
                            },
                            AgentEvent::ToolArgsRewritten {
                                call_id: "call_rw".to_string(),
                                label: agent::capabilities_core::tool_label("read", &run_args),
                                args: run_args,
                            },
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        // The run waits on the answer, as the real one does.
                        loop {
                            match op_rx.recv().await {
                                Some(
                                    AgentOp::ApprovalResponse { .. }
                                    | AgentOp::Cancel
                                    | AgentOp::CancelDenied,
                                )
                                | None => break,
                                Some(_) => {}
                            }
                        }
                        for event in [
                            AgentEvent::ToolEnd {
                                call_id: "call_rw".to_string(),
                                result: "{}".to_string(),
                                held: None,
                            },
                            AgentEvent::Done {
                                input_tokens: 1,
                                output_tokens: 1,
                            },
                            AgentEvent::TurnIdle,
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if repeat_cut_then_text {
                        for event in [
                            AgentEvent::TextDelta {
                                data: "First.LOOP".to_string(),
                            },
                            AgentEvent::RepeatCut {
                                dropped: 600,
                                bytes: 4,
                            },
                            AgentEvent::TextDelta {
                                data: "Then.".to_string(),
                            },
                            AgentEvent::Done {
                                input_tokens: 1,
                                output_tokens: 1,
                            },
                            AgentEvent::TurnIdle,
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if repeat_cut_rejected {
                        for event in [
                            AgentEvent::TextDelta {
                                data: "Draft.LOOP".to_string(),
                            },
                            AgentEvent::RepeatCut {
                                dropped: 600,
                                bytes: 4,
                            },
                            AgentEvent::DraftRejected {
                                capability: "grounding".to_string(),
                                reason: "unsupported claim".to_string(),
                                draft_solid_bytes: None,
                            },
                            AgentEvent::TextDelta {
                                data: "Final.".to_string(),
                            },
                            AgentEvent::Done {
                                input_tokens: 1,
                                output_tokens: 1,
                            },
                            AgentEvent::TurnIdle,
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if repeat_cut {
                        for event in [
                            AgentEvent::TextDelta {
                                data: "Answered.LOOP".to_string(),
                            },
                            AgentEvent::RepeatCut {
                                dropped: 600,
                                bytes: 4,
                            },
                            AgentEvent::Done {
                                input_tokens: 1,
                                output_tokens: 1,
                            },
                            AgentEvent::TurnIdle,
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if blank_then_thought {
                        for event in [
                            AgentEvent::TextDelta {
                                data: "\n".to_string(),
                            },
                            AgentEvent::ThinkingDelta {
                                data: "hmm".to_string(),
                            },
                            AgentEvent::TextDelta {
                                data: "Answered.".to_string(),
                            },
                            AgentEvent::Done {
                                input_tokens: 1,
                                output_tokens: 1,
                            },
                            AgentEvent::TurnIdle,
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if let Some(which) = notice_then_rejected {
                        let notices = if which == "cut" {
                            vec![AgentEvent::PromptCut {
                                expected: 9_100,
                                reported: 4_000,
                            }]
                        } else {
                            vec![
                                AgentEvent::Compacting,
                                AgentEvent::Compacted {
                                    before: 30,
                                    after: 2,
                                    in_turn: true,
                                    summary: None,
                                },
                            ]
                        };
                        let mut events = vec![AgentEvent::TextDelta {
                            data: "Draft.".to_string(),
                        }];
                        events.extend(notices);
                        // Text streams after the notice, as a run that compacts
                        // before a request goes on.
                        events.push(AgentEvent::TextDelta {
                            data: "More.".to_string(),
                        });
                        events.extend([
                            AgentEvent::DraftRejected {
                                capability: "grounding".to_string(),
                                reason: "unsupported claim".to_string(),
                                draft_solid_bytes: None,
                            },
                            AgentEvent::TextDelta {
                                data: "Final.".to_string(),
                            },
                            AgentEvent::Done {
                                input_tokens: 1,
                                output_tokens: 1,
                            },
                            AgentEvent::TurnIdle,
                        ]);
                        for event in events {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if repeat_cut_then_text_rejected {
                        for event in [
                            AgentEvent::TextDelta {
                                data: "First.LOOP".to_string(),
                            },
                            AgentEvent::RepeatCut {
                                dropped: 600,
                                bytes: 4,
                            },
                            AgentEvent::TextDelta {
                                data: "Then.".to_string(),
                            },
                            AgentEvent::DraftRejected {
                                capability: "grounding".to_string(),
                                reason: "unsupported claim".to_string(),
                                draft_solid_bytes: None,
                            },
                            AgentEvent::TextDelta {
                                data: "Final.".to_string(),
                            },
                            AgentEvent::Done {
                                input_tokens: 1,
                                output_tokens: 1,
                            },
                            AgentEvent::TurnIdle,
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if continued_thoughts || text_thought_text {
                        let delta = |data: &str| AgentEvent::TextDelta {
                            data: data.to_string(),
                        };
                        let thought = |data: &str| AgentEvent::ThinkingDelta {
                            data: data.to_string(),
                        };
                        let mut events = if continued_thoughts {
                            vec![
                                delta("Hello wor"),
                                thought("t1"),
                                delta("ld draft"),
                                thought("t2"),
                                AgentEvent::DraftRejected {
                                    capability: "lulu".to_string(),
                                    reason: "the reply was stopped".to_string(),
                                    draft_solid_bytes: Some(7),
                                },
                                AgentEvent::ThinkingCut {
                                    thought: 2_500,
                                    limit: 2_000,
                                    recovery: agent::ThinkingRecovery::ReasoningOff,
                                },
                                delta("ld!"),
                            ]
                        } else {
                            vec![
                                delta("First."),
                                thought("hmm"),
                                delta("Second."),
                                AgentEvent::DraftRejected {
                                    capability: "grounding".to_string(),
                                    reason: "unsupported claim".to_string(),
                                    draft_solid_bytes: None,
                                },
                                delta("Final."),
                            ]
                        };
                        events.extend([
                            AgentEvent::Done {
                                input_tokens: 1,
                                output_tokens: 1,
                            },
                            AgentEvent::TurnIdle,
                        ]);
                        for event in events {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if continued_then_cut {
                        // The reply was cut at the length limit and continued:
                        // the text of both streams reaches the frontend as
                        // one, and the second stream's is the draft.
                        let mut events = vec![
                            AgentEvent::TextDelta {
                                data: "Hello wor".to_string(),
                            },
                            AgentEvent::TextDelta {
                                data: "ld draft".to_string(),
                            },
                            AgentEvent::DraftRejected {
                                capability: "lulu".to_string(),
                                reason: "the reply was stopped while the model was still thinking"
                                    .to_string(),
                                draft_solid_bytes: Some(7),
                            },
                            AgentEvent::ThinkingCut {
                                thought: 2_500,
                                limit: 2_000,
                                recovery: agent::ThinkingRecovery::ReasoningOff,
                            },
                            AgentEvent::TextDelta {
                                data: "ld!".to_string(),
                            },
                        ];
                        if continued_vetoed {
                            // The gate judges the reply whole: the first part
                            // is taken back with the rest, and a rewrite stands.
                            events.extend([
                                AgentEvent::DraftRejected {
                                    capability: "grounding".to_string(),
                                    reason: "unsupported claim".to_string(),
                                    draft_solid_bytes: None,
                                },
                                AgentEvent::TextDelta {
                                    data: "Rewritten.".to_string(),
                                },
                            ]);
                        }
                        if continued_incomplete {
                            events.push(AgentEvent::TurnIncomplete {
                                ending: agent::TurnIncomplete {
                                    reason: agent::IncompleteReason::MaxTokens,
                                    promised: String::new(),
                                    recovery_spent: false,
                                },
                            });
                        }
                        events.extend([
                            AgentEvent::Done {
                                input_tokens: 1,
                                output_tokens: 1,
                            },
                            AgentEvent::TurnIdle,
                        ]);
                        for event in events {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if thinking_told {
                        for event in [
                            AgentEvent::ThinkingRepeat {
                                thought: 1_200,
                                looped: 300,
                                recovery: agent::ThinkingRecovery::Told,
                            },
                            AgentEvent::TextDelta {
                                data: "Answered.".to_string(),
                            },
                            AgentEvent::Done {
                                input_tokens: 1,
                                output_tokens: 1,
                            },
                            AgentEvent::TurnIdle,
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if thinking_cut {
                        for event in [
                            AgentEvent::TextDelta {
                                data: "Let me think.".to_string(),
                            },
                            AgentEvent::ThinkingDelta {
                                data: "hmm".to_string(),
                            },
                            AgentEvent::DraftRejected {
                                capability: "lulu".to_string(),
                                reason: "the reply was stopped while the model was still thinking"
                                    .to_string(),
                                draft_solid_bytes: Some(11),
                            },
                            AgentEvent::ThinkingCut {
                                thought: 2_500,
                                limit: 2_000,
                                recovery: agent::ThinkingRecovery::ReasoningOff,
                            },
                            AgentEvent::TextDelta {
                                data: "Answered.".to_string(),
                            },
                            AgentEvent::Done {
                                input_tokens: 1,
                                output_tokens: 1,
                            },
                            AgentEvent::TurnIdle,
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if cut {
                        for event in [
                            AgentEvent::TextDelta {
                                data: "Reading.".to_string(),
                            },
                            AgentEvent::PromptCut {
                                expected: 9_100,
                                reported: 4_000,
                            },
                            AgentEvent::TextDelta {
                                data: "Answered.".to_string(),
                            },
                            AgentEvent::Done {
                                input_tokens: 1,
                                output_tokens: 1,
                            },
                            AgentEvent::TurnIdle,
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if slow_approval {
                        // The request is announced first, the start follows
                        // it a while later (the answer is awaited), and the
                        // call ends at once.
                        let args = json!({ "command": "echo hi" });
                        let _ = event_tx
                            .send(AgentEvent::ApprovalRequest {
                                approval_id: 7,
                                tool_name: "bash".to_string(),
                                session_rule: None,
                                label: agent::capabilities_core::tool_label("bash", &args),
                                args: args.clone(),
                                call_id: "call_slow".to_string(),
                                findings: Vec::new(),
                            })
                            .await;
                        tokio::time::sleep(SLOW_APPROVAL_WAIT).await;
                        for event in [
                            AgentEvent::ToolStart {
                                label: agent::capabilities_core::tool_label("bash", &args),
                                name: "bash".to_string(),
                                args,
                                call_id: "call_slow".to_string(),
                            },
                            AgentEvent::ToolEnd {
                                call_id: "call_slow".to_string(),
                                result: r#"{"summary":"exit=0: hi"}"#.to_string(),
                                held: None,
                            },
                            AgentEvent::Done {
                                input_tokens: 1,
                                output_tokens: 1,
                            },
                            AgentEvent::TurnIdle,
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if let Some(incomplete) = lost_end {
                        // A call that starts and never ends, then the turn
                        // finishes (or stops before finishing).
                        let args = json!({ "command": "sleep 60" });
                        let mut events = vec![AgentEvent::ToolStart {
                            label: agent::capabilities_core::tool_label("bash", &args),
                            name: "bash".to_string(),
                            args,
                            call_id: "call_lost".to_string(),
                        }];
                        if incomplete {
                            events.push(AgentEvent::TurnIncomplete {
                                ending: lost_end_ending(),
                            });
                        }
                        events.push(AgentEvent::Done {
                            input_tokens: 1,
                            output_tokens: 1,
                        });
                        events.push(AgentEvent::TurnIdle);
                        for event in events {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if held_turn {
                        let _ = event_tx
                            .send(AgentEvent::TextDelta {
                                data: "Working.".to_string(),
                            })
                            .await;
                        while !matches!(
                            op_rx.recv().await,
                            Some(AgentOp::Cancel | AgentOp::CancelDenied) | None
                        ) {}
                        record.lock().unwrap().cancels += 1;
                        for event in [
                            AgentEvent::Error {
                                source: AgentErrorSource::Cancel,
                                message: "Cancelled".to_string(),
                            },
                            AgentEvent::TurnIdle,
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if stops_mid_call {
                        let args = json!({ "command": "sleep 60" });
                        for event in [
                            AgentEvent::ToolStart {
                                label: agent::capabilities_core::tool_label("bash", &args),
                                name: "bash".to_string(),
                                args,
                                call_id: "call_9".to_string(),
                            },
                            AgentEvent::Error {
                                source: AgentErrorSource::Cancel,
                                message: "Cancelled".to_string(),
                            },
                            AgentEvent::TurnIdle,
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if compacts_in_turn {
                        for event in [
                            AgentEvent::Compacting,
                            AgentEvent::Compacted {
                                before: 30,
                                after: 2,
                                in_turn: true,
                                summary: None,
                            },
                            AgentEvent::TextDelta {
                                data: "Answered.".to_string(),
                            },
                            AgentEvent::Done {
                                input_tokens: 1,
                                output_tokens: 1,
                            },
                            AgentEvent::TurnIdle,
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if compacts {
                        for event in [
                            AgentEvent::TextDelta {
                                data: "Answered.".to_string(),
                            },
                            AgentEvent::Done {
                                input_tokens: 1,
                                output_tokens: 1,
                            },
                            AgentEvent::Compacted {
                                before: 42,
                                after: 6,
                                in_turn: false,
                                summary: None,
                            },
                            AgentEvent::TurnIdle,
                        ] {
                            let _ = event_tx.send(event).await;
                        }
                        continue;
                    }
                    if steps || clamped_run || held_call {
                        let script: Vec<_> = if clamped_run {
                            vec![clamped_bash_step()]
                        } else if held_call {
                            vec![(
                                "read",
                                json!({ "path": "a.rs" }),
                                json!({
                                    "code": "error",
                                    "error": "repeated call: you already made this exact `read` \
                                              call and nothing has changed since, so it was not \
                                              run again.",
                                }),
                            )]
                        } else {
                            scripted_steps().into_iter().collect()
                        };
                        for (at, (tool, args, result)) in script.into_iter().enumerate() {
                            let call_id = format!("step_{at}");
                            if !held_end_only {
                                let _ = event_tx
                                    .send(AgentEvent::ToolStart {
                                        label: agent::capabilities_core::tool_label(tool, &args),
                                        name: tool.to_string(),
                                        args,
                                        call_id: call_id.clone(),
                                    })
                                    .await;
                            }
                            let _ = event_tx
                                .send(AgentEvent::ToolEnd {
                                    call_id,
                                    result: result.to_string(),
                                    held: held_call.then_some(agent::Held::Repeated),
                                })
                                .await;
                        }
                        let _ = event_tx
                            .send(AgentEvent::TextDelta {
                                data: "Done.".to_string(),
                            })
                            .await;
                        let _ = event_tx
                            .send(AgentEvent::Done {
                                input_tokens: 1,
                                output_tokens: 1,
                            })
                            .await;
                        let _ = event_tx.send(AgentEvent::TurnIdle).await;
                        continue;
                    }
                    if out_of_memory {
                        let _ = event_tx
                            .send(AgentEvent::Error {
                                source: AgentErrorSource::OutOfMemory,
                                message: "Model does not fit under the dynamic memory ceiling"
                                    .to_string(),
                            })
                            .await;
                        let _ = event_tx.send(AgentEvent::TurnIdle).await;
                        continue;
                    }
                    if fail {
                        // Some answer text, then the run fails.
                        let _ = event_tx
                            .send(AgentEvent::TextDelta {
                                data: "Half an answer".to_string(),
                            })
                            .await;
                        let _ = event_tx
                            .send(AgentEvent::Error {
                                source: AgentErrorSource::Run,
                                message: "model unreachable".to_string(),
                            })
                            .await;
                        let _ = event_tx.send(AgentEvent::TurnIdle).await;
                        continue;
                    }
                    if let Some((reason, recovery_spent)) = incomplete {
                        // Narration, a thought behind it, then the turn stops
                        // before finishing.
                        let _ = event_tx
                            .send(AgentEvent::TextDelta {
                                data: "Let me read the rest:".to_string(),
                            })
                            .await;
                        let _ = event_tx
                            .send(AgentEvent::ThinkingDelta {
                                data: "hmm".to_string(),
                            })
                            .await;
                        let _ = event_tx
                            .send(AgentEvent::TurnIncomplete {
                                ending: agent::TurnIncomplete {
                                    reason,
                                    promised: "Let me read the rest:".to_string(),
                                    recovery_spent,
                                },
                            })
                            .await;
                        let _ = event_tx
                            .send(AgentEvent::Done {
                                input_tokens: 1,
                                output_tokens: 1,
                            })
                            .await;
                        let _ = event_tx.send(AgentEvent::TurnIdle).await;
                        continue;
                    }
                    // Text before the call, streamed in two pieces.
                    for piece in ["Let me ", "run it."] {
                        let _ = event_tx
                            .send(AgentEvent::TextDelta {
                                data: piece.to_string(),
                            })
                            .await;
                    }
                    let allow = bypass || {
                        let args = json!({ "command": command });
                        let start = AgentEvent::ToolStart {
                            label: agent::capabilities_core::tool_label(
                                "bash",
                                &json!({ "command": "echo hi" }),
                            ),
                            name: "bash".to_string(),
                            args: json!({ "command": "echo hi" }),
                            call_id: "call_1".to_string(),
                        };
                        // The start can win the race against the request.
                        let start = if start_first {
                            let _ = event_tx.send(start).await;
                            None
                        } else {
                            Some(start)
                        };
                        let _ = event_tx
                            .send(AgentEvent::ApprovalRequest {
                                approval_id: 7,
                                tool_name: "bash".to_string(),
                                session_rule: SessionRule::for_call("bash", &args)
                                    .map(|rule| rule.words().to_string()),
                                label: agent::capabilities_core::tool_label("bash", &args),
                                args,
                                call_id: "call_1".to_string(),
                                findings: if risky {
                                    vec![agent::model::RiskFinding {
                                        rule: "delete".to_string(),
                                        reason: "deletes your home directory".to_string(),
                                        target: Some("~".to_string()),
                                        instead: None,
                                    }]
                                } else {
                                    Vec::new()
                                },
                            })
                            .await;
                        // The call's start comes through the run's relay,
                        // the request straight from the gate: as with the
                        // real agent, the start follows the request.
                        if let Some(start) = start {
                            let _ = event_tx.send(start).await;
                        }
                        let answer = loop {
                            match op_rx.recv().await {
                                Some(AgentOp::ApprovalResponse { answer, .. }) => break answer,
                                Some(AgentOp::Cancel | AgentOp::CancelDenied) | None => {
                                    break ApprovalAnswer::Deny
                                }
                                Some(_) => {}
                            }
                        };
                        record.lock().unwrap().approvals.push(answer);
                        // A deny is followed by a stop, as the TUI sends
                        // it: the turn ends cancelled, as the real agent
                        // ends it, with an error and then `TurnIdle`.
                        if answer == ApprovalAnswer::Deny {
                            // Without the stop the test fails here, at once.
                            let next =
                                tokio::time::timeout(Duration::from_millis(500), op_rx.recv())
                                    .await;
                            if let Ok(Some(AgentOp::CancelDenied)) = next {
                                record.lock().unwrap().stops_after_deny += 1;
                                let _ = event_tx
                                    .send(AgentEvent::Error {
                                        source: AgentErrorSource::Cancel,
                                        message: "Cancelled".to_string(),
                                    })
                                    .await;
                                let _ = event_tx.send(AgentEvent::TurnIdle).await;
                                continue;
                            }
                        }
                        answer != ApprovalAnswer::Deny
                    };
                    if bypass {
                        let _ = event_tx
                            .send(AgentEvent::ToolStart {
                                label: agent::capabilities_core::tool_label(
                                    "bash",
                                    &json!({ "command": "echo hi" }),
                                ),
                                name: "bash".to_string(),
                                args: json!({ "command": "echo hi" }),
                                call_id: "call_1".to_string(),
                            })
                            .await;
                    }
                    let result = if allow {
                        r#"{"summary":"exit=0: hi"}"#
                    } else {
                        r#"{"code":"error","error":"denied"}"#
                    };
                    let _ = event_tx
                        .send(AgentEvent::ToolEnd {
                            call_id: "call_1".to_string(),
                            result: result.to_string(),
                            held: None,
                        })
                        .await;
                    // A draft a capability sends back, then the answer.
                    let _ = event_tx
                        .send(AgentEvent::TextDelta {
                            data: "It printed something.".to_string(),
                        })
                        .await;
                    let _ = event_tx
                        .send(AgentEvent::DraftRejected {
                            capability: "grounding".to_string(),
                            reason: "say what it printed\nquote the output".to_string(),
                            draft_solid_bytes: None,
                        })
                        .await;
                    let _ = event_tx
                        .send(AgentEvent::TextDelta {
                            data: "The command printed hi.".to_string(),
                        })
                        .await;
                    let _ = event_tx
                        .send(AgentEvent::Done {
                            input_tokens: 1,
                            output_tokens: 1,
                        })
                        .await;
                    let _ = event_tx.send(AgentEvent::TurnIdle).await;
                }
                _ => {}
            }
        }
    });
    seen
}

/// What the client side collected while a scenario ran.
#[derive(Default)]
struct ClientSide {
    updates: Vec<SessionUpdate>,
    permission_requests: Vec<RequestPermissionRequest>,
    terminal: EditorTerminal,
}

/// The editor's terminal, as a scenario scripts it: by default a command
/// that ends at once with exit 0.
#[derive(Default)]
struct EditorTerminal {
    /// `terminal/create` answers only after this long.
    create_delay: Duration,
    /// The command never ends by itself: `terminal/wait_for_exit` answers
    /// once the terminal is killed.
    hold: bool,
    /// What the editor was asked, in order: `create`, `wait`, `kill`,
    /// `release`.
    asked: Vec<&'static str>,
}

impl ClientSide {
    fn asked(&self, what: &'static str) -> bool {
        self.terminal.asked.contains(&what)
    }
}

struct Harness {
    /// The agent's event channel: a scenario sends what the agent would.
    /// Weak, so a scenario that makes the agent go away closes the channel.
    events: mpsc::WeakSender<AgentEvent>,
    seen: Arc<StdMutex<Seen>>,
    client: Arc<StdMutex<ClientSide>>,
    store: Arc<dyn agent::capabilities_core::SessionMemory>,
    /// The server's state, to see what its prompts do (how many wait).
    state: Arc<AcpState>,
    dir: TempDir,
}

struct TempDir(PathBuf);
impl TempDir {
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        // The clock alone is not unique: macOS reports microseconds, so
        // two tests starting together would share (and delete) one dir.
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let mut p = std::env::temp_dir();
        p.push(format!(
            "lulu-acp-proto-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Run `scenario` as the editor against a live server: the scripted agent
/// behind it, the client's permission answers fixed to `decision`. Returns
/// what both sides saw once the scenario has returned.
async fn run<R: Send + 'static>(
    decision: &'static str,
    model: Option<&str>,
    scenario: impl AsyncFnOnce(ConnectionTo<Agent>, &Harness) -> Result<R> + Send + 'static,
) -> (R, Harness) {
    run_in("manual", decision, model, scenario).await
}

/// [`run`], with `default_mode` as the configured permission mode.
async fn run_in<R: Send + 'static>(
    default_mode: &'static str,
    decision: &'static str,
    model: Option<&str>,
    scenario: impl AsyncFnOnce(ConnectionTo<Agent>, &Harness) -> Result<R> + Send + 'static,
) -> (R, Harness) {
    let mut cfg = Config::default();
    let mut provider = agent::ProviderConfig {
        effort_levels: Some(openai_levels()),
        ..Default::default()
    };
    provider
        .models
        .insert("alpha".to_string(), agent::config::ModelSettings::default());
    cfg.providers.insert(ProviderName::openai(), provider);
    run_with(cfg, default_mode, decision, model, scenario).await
}

/// [`run_in`] over `cfg`, the configuration the server starts with.
async fn run_with<R: Send + 'static>(
    cfg: Config,
    default_mode: &'static str,
    decision: &'static str,
    model: Option<&str>,
    scenario: impl AsyncFnOnce(ConnectionTo<Agent>, &Harness) -> Result<R> + Send + 'static,
) -> (R, Harness) {
    run_registered(
        cfg,
        Arc::new(agent::Registry::new()),
        default_mode,
        decision,
        model,
        scenario,
    )
    .await
}

/// [`run_with`] over `registry`, the capabilities the server reads settings
/// from (the page of `/security` lists io's sandbox switches from it).
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn run_registered<R: Send + 'static>(
    mut cfg: Config,
    registry: Arc<agent::Registry>,
    default_mode: &'static str,
    decision: &'static str,
    model: Option<&str>,
    scenario: impl AsyncFnOnce(ConnectionTo<Agent>, &Harness) -> Result<R> + Send + 'static,
) -> (R, Harness) {
    use capability_permission::PermissionConfigExt;
    let dir = TempDir::new();
    let store: Arc<dyn agent::capabilities_core::SessionMemory> = Arc::new(
        capability_memory::FileMemory::at(dir.0.join("session-records")),
    );
    let (op_tx, op_rx) = mpsc::channel(16);
    let (event_tx, event_rx) = mpsc::channel(16);
    let events = event_tx.downgrade();
    let seen = scripted_agent(op_rx, event_tx, default_mode);
    cfg.set_permission_mode(default_mode);
    let cfg = Arc::new(cfg);
    let state = AcpState::new(
        op_tx,
        event_rx,
        model.map(|m| m.parse().unwrap()),
        cfg.clone(),
        // A saved default lands in the scenario's own folder.
        GlobalConfig::new(cfg, dir.0.join("config.yaml")),
        store.clone(),
        registry,
    );
    let (agent_side, client_side) = Channel::duplex();
    let server = tokio::spawn(serve_on(agent_side, state.clone()));

    let client = Arc::new(StdMutex::new(ClientSide::default()));
    let harness = Harness {
        events,
        seen,
        client: client.clone(),
        store,
        state,
        dir,
    };
    let (updates_sink, requests_sink) = (client.clone(), client.clone());
    let (terminal_create, terminal_wait) = (client.clone(), client.clone());
    let (terminal_kill, terminal_release) = (client.clone(), client.clone());
    let result = tokio::time::timeout(
        Duration::from_secs(10),
        Client
            .builder()
            .on_receive_notification(
                async move |notification: SessionNotification, _cx: ConnectionTo<Agent>| {
                    updates_sink
                        .lock()
                        .unwrap()
                        .updates
                        .push(notification.update);
                    Ok(())
                },
                on_receive_notification!(),
            )
            // The editor's terminal, for a client that offers one (see
            // `EditorTerminal`). Each answer is its own task, so a wait that
            // is held does not stop the kill that ends it from being read.
            .on_receive_request(
                async move |_: CreateTerminalRequest, responder, cx: ConnectionTo<Agent>| {
                    let editor = terminal_create.clone();
                    cx.spawn(async move {
                        let delay = {
                            let mut editor = editor.lock().unwrap();
                            editor.terminal.asked.push("create");
                            editor.terminal.create_delay
                        };
                        tokio::time::sleep(delay).await;
                        responder.respond(CreateTerminalResponse::new("editor-terminal"))
                    })
                },
                on_receive_request!(),
            )
            .on_receive_request(
                async move |_: WaitForTerminalExitRequest, responder, cx: ConnectionTo<Agent>| {
                    let editor = terminal_wait.clone();
                    cx.spawn(async move {
                        let hold = {
                            let mut editor = editor.lock().unwrap();
                            editor.terminal.asked.push("wait");
                            editor.terminal.hold
                        };
                        while hold && !editor.lock().unwrap().asked("kill") {
                            tokio::time::sleep(Duration::from_millis(10)).await;
                        }
                        let status = if hold {
                            TerminalExitStatus::new().signal("SIGKILL".to_string())
                        } else {
                            TerminalExitStatus::new().exit_code(0_u32)
                        };
                        responder.respond(WaitForTerminalExitResponse::new(status))
                    })
                },
                on_receive_request!(),
            )
            .on_receive_request(
                async move |_: KillTerminalRequest, responder, _cx: ConnectionTo<Agent>| {
                    terminal_kill.lock().unwrap().terminal.asked.push("kill");
                    responder.respond(KillTerminalResponse::new())
                },
                on_receive_request!(),
            )
            .on_receive_request(
                async move |_: ReleaseTerminalRequest, responder, _cx: ConnectionTo<Agent>| {
                    terminal_release
                        .lock()
                        .unwrap()
                        .terminal
                        .asked
                        .push("release");
                    responder.respond(ReleaseTerminalResponse::new())
                },
                on_receive_request!(),
            )
            .on_receive_request(
                async move |req: RequestPermissionRequest, responder, _cx: ConnectionTo<Agent>| {
                    // `delete_then_<choice>` answers the first question `delete`
                    // and every later one `<choice>`: `/resume delete`, then
                    // what it asks about the session's worktree.
                    let decision = {
                        let mut sink = requests_sink.lock().unwrap();
                        let first = sink.permission_requests.is_empty();
                        sink.permission_requests.push(req);
                        match decision.strip_prefix("delete_then_") {
                            Some(_) if first => "delete",
                            Some(choice) => choice,
                            None => decision,
                        }
                    };
                    // `<choice>_late` is the editor taking its time to answer.
                    let decision = match decision.strip_suffix("_late") {
                        Some(choice) => {
                            tokio::time::sleep(LATE_ANSWER_WAIT).await;
                            choice
                        }
                        None => decision,
                    };
                    // `error` is the editor answering with a JSON-RPC error.
                    if decision == "error" {
                        return responder.respond_with_internal_error("the editor failed");
                    }
                    // `cancelled` is the editor closing the question unanswered.
                    let outcome = if decision == "cancelled" {
                        RequestPermissionOutcome::Cancelled
                    } else {
                        RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(decision))
                    };
                    responder.respond(RequestPermissionResponse::new(outcome))
                },
                on_receive_request!(),
            )
            .connect_with(client_side, async move |cx| {
                let out = scenario(cx, &harness).await?;
                Ok((out, harness))
            }),
    )
    .await
    .expect("the scenario finishes within its budget")
    .expect("the scenario succeeds");
    server.abort();
    result
}

async fn initialize_and_open(cx: &ConnectionTo<Agent>, cwd: &Path) -> Result<SessionId> {
    let init = cx
        .send_request(InitializeRequest::new(ProtocolVersion::LATEST))
        .block_task()
        .await?;
    assert!(init.agent_capabilities.load_session);
    let session = cx
        .send_request(NewSessionRequest::new(cwd.to_path_buf()))
        .block_task()
        .await?;
    Ok(session.session_id)
}

/// The statuses `call_id`'s entry went through, from its `tool_call` and
/// every `tool_call_update` that set one, in order.
fn call_statuses(updates: &[SessionUpdate], call_id: &str) -> Vec<serde_json::Value> {
    updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::ToolCall(call) if call.tool_call_id.0.as_ref() == call_id => {
                Some(serde_json::to_value(call.status).unwrap())
            }
            SessionUpdate::ToolCallUpdate(update) if update.tool_call_id.0.as_ref() == call_id => {
                update
                    .fields
                    .status
                    .map(|status| serde_json::to_value(status).unwrap())
            }
            _ => None,
        })
        .collect()
}

/// Each chunk's kind, text and message id, in order; `None` for an update
/// that is no chunk.
fn chunk_messages(updates: &[SessionUpdate]) -> Vec<(&'static str, String, Option<String>)> {
    updates
        .iter()
        .filter_map(|update| {
            let (kind, chunk) = match update {
                SessionUpdate::UserMessageChunk(chunk) => ("user", chunk),
                SessionUpdate::AgentMessageChunk(chunk) => ("agent", chunk),
                SessionUpdate::AgentThoughtChunk(chunk) => ("thought", chunk),
                _ => return None,
            };
            let text = match &chunk.content {
                ContentBlock::Text(text) => text.text.clone(),
                _ => String::new(),
            };
            Some((
                kind,
                text,
                chunk.message_id.as_ref().map(|id| id.0.to_string()),
            ))
        })
        .collect()
}

fn update_kinds(updates: &[SessionUpdate]) -> Vec<&'static str> {
    updates
        .iter()
        .map(|update| match update {
            SessionUpdate::UserMessageChunk(_) => "user",
            SessionUpdate::AgentMessageChunk(_) => "agent",
            SessionUpdate::AgentThoughtChunk(_) => "thought",
            SessionUpdate::ToolCall(_) => "call",
            SessionUpdate::ToolCallUpdate(_) => "call_update",
            SessionUpdate::AvailableCommandsUpdate(_) => "commands",
            _ => "other",
        })
        .collect()
}

/// The calls a `!cmd` made, in order: each `tool_call` and `tool_call_update`
/// as `(kind, id, title)`, the title being the one that update set.
fn bang_calls(updates: &[SessionUpdate]) -> Vec<(&'static str, String, Option<String>)> {
    updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::ToolCall(call) => Some((
                "call",
                call.tool_call_id.0.to_string(),
                Some(call.title.clone()),
            )),
            SessionUpdate::ToolCallUpdate(update) => Some((
                "call_update",
                update.tool_call_id.0.to_string(),
                update.fields.title.clone(),
            )),
            _ => None,
        })
        .collect()
}

/// A `!cmd` is one call that starts `in_progress` and ends in an update to
/// the same id, `completed`, titled with the SDK's words and the time, whether
/// the editor has a terminal or not.
#[tokio::test]
async fn a_bang_command_is_one_call_that_starts_and_ends_on_either_path() {
    for terminal in [false, true] {
        let ((), harness) = run("allow", Some("openai:alpha"), async move |cx, harness| {
            cx.send_request(
                InitializeRequest::new(ProtocolVersion::LATEST)
                    .client_capabilities(ClientCapabilities::new().terminal(terminal)),
            )
            .block_task()
            .await?;
            let session = cx
                .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?;
            cx.send_request(PromptRequest::new(
                session.session_id,
                vec![ContentBlock::Text(TextContent::new("!pwd".to_string()))],
            ))
            .block_task()
            .await?;
            Ok(())
        })
        .await;
        let client = harness.client.lock().unwrap();
        let calls = bang_calls(&client.updates);
        let kinds: Vec<&str> = calls.iter().map(|(kind, ..)| *kind).collect();
        assert_eq!(kinds, ["call", "call_update"], "terminal: {terminal}");
        assert_eq!(calls[0].1, calls[1].1, "one call, terminal: {terminal}");
        assert_eq!(calls[0].2.as_deref(), Some("Run pwd"), "{terminal}");
        let ended = calls[1].2.as_deref().unwrap_or_default();
        assert!(ended.starts_with("Run pwd · "), "{ended}");
        let id = &calls[0].1;
        assert_eq!(
            call_statuses(&client.updates, id),
            ["in_progress", "completed"],
            "terminal: {terminal}"
        );
    }
}

/// Initialize the editor, with or without a terminal, and open a thread in
/// `folder`.
async fn open_thread(cx: &ConnectionTo<Agent>, terminal: bool, folder: &Path) -> Result<SessionId> {
    cx.send_request(
        InitializeRequest::new(ProtocolVersion::LATEST)
            .client_capabilities(ClientCapabilities::new().terminal(terminal)),
    )
    .block_task()
    .await?;
    new_thread(cx, folder).await
}

/// Open another thread in `folder`.
async fn new_thread(cx: &ConnectionTo<Agent>, folder: &Path) -> Result<SessionId> {
    Ok(cx
        .send_request(NewSessionRequest::new(folder.to_path_buf()))
        .block_task()
        .await?
        .session_id)
}

/// Type `!cmd` into thread `session`, and send `session/cancel` for thread
/// `cancels` once `running` says the command runs. Gives how the prompt
/// ended, within a budget a hung prompt does not outlast.
async fn bang_then_cancel(
    cx: &ConnectionTo<Agent>,
    session: &SessionId,
    cancels: &SessionId,
    cmd: String,
    running: impl Fn() -> bool,
) -> Result<StopReason> {
    let prompt = cx
        .send_request(PromptRequest::new(
            session.clone(),
            vec![ContentBlock::Text(TextContent::new(cmd))],
        ))
        .block_task();
    let cancel = async {
        while !running() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        cx.send_notification(CancelNotification::new(cancels.clone()))
    };
    let (response, sent) =
        tokio::join!(tokio::time::timeout(Duration::from_secs(5), prompt), cancel);
    sent?;
    Ok(response
        .expect("the prompt ends well before the 2 minutes of a `!cmd`'s timeout")?
        .stop_reason)
}

/// Whether `pid` is a process that still runs.
fn process_runs(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Wait for `pid` to be gone, which a kill needs a moment for.
async fn gone_soon(pid: &str) -> bool {
    for _ in 0..100 {
        if !process_runs(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

/// A `session/cancel` while the fallback runs a `!cmd` kills the shell and what
/// it started (the command is no `exec`: its `sleep` is a grandchild), ends the
/// call `failed` with the SDK's words for a stopped step, and ends the prompt
/// `cancelled`, long before the 2 minutes of the command's timeout.
#[tokio::test]
async fn a_cancel_stops_a_bang_command_the_fallback_runs() {
    let started = std::time::Instant::now();
    let ((stop, pids), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let (shell, child) = (harness.dir.0.join("shell"), harness.dir.0.join("child"));
        let cmd = format!(
            "!echo $$ > {}; sleep 30 & echo $! > {}; wait",
            shell.display(),
            child.display()
        );
        let thread = open_thread(&cx, false, &harness.dir.0).await?;
        let stop = bang_then_cancel(&cx, &thread, &thread, cmd, || {
            std::fs::read_to_string(&child).is_ok_and(|pid| pid.ends_with('\n'))
        })
        .await?;
        let pid = |file: &Path| std::fs::read_to_string(file).unwrap().trim().to_string();
        Ok((stop, [pid(&shell), pid(&child)]))
    })
    .await;
    assert_eq!(stop, StopReason::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(10));
    for pid in &pids {
        assert!(
            gone_soon(pid).await,
            "{pid} is killed, the shell and its grandchild alike"
        );
    }
    let client = harness.client.lock().unwrap();
    let calls = bang_calls(&client.updates);
    let kinds: Vec<&str> = calls.iter().map(|(kind, ..)| *kind).collect();
    assert_eq!(kinds, ["call", "call_update"]);
    assert_eq!(
        call_statuses(&client.updates, &calls[0].1),
        ["in_progress", "failed"]
    );
    let ended = calls[1].2.as_deref().unwrap_or_default();
    assert!(ended.starts_with("Run echo "), "{ended}");
    assert_eq!(
        last_call_text(&client.updates).as_deref(),
        Some(agent::present::STEP_STOPPED)
    );
}

/// The text the last `tool_call_update` that carries one shows.
fn last_call_text(updates: &[SessionUpdate]) -> Option<String> {
    updates.iter().rev().find_map(|update| match update {
        SessionUpdate::ToolCallUpdate(update) => {
            update
                .fields
                .content
                .iter()
                .flatten()
                .find_map(|content| match content {
                    ToolCallContent::Content(content) => match &content.content {
                        ContentBlock::Text(text) => Some(text.text.clone()),
                        _ => None,
                    },
                    _ => None,
                })
        }
        _ => None,
    })
}

/// A `session/cancel` while the editor's terminal runs a `!cmd` asks the
/// editor to kill it and then to release it, ends the call `failed` with the
/// title of a stopped step, and ends the prompt `cancelled`. The second case
/// cancels while the terminal is still being created: the cancel lands before
/// the wait begins and still stops it.
#[tokio::test]
async fn a_cancel_stops_a_bang_command_the_editors_terminal_runs() {
    for (create_delay, started) in [
        (Duration::ZERO, "wait"),
        (Duration::from_millis(300), "create"),
    ] {
        let (stop, harness) = run("allow", Some("openai:alpha"), async move |cx, harness| {
            {
                let mut client = harness.client.lock().unwrap();
                client.terminal.hold = true;
                client.terminal.create_delay = create_delay;
            }
            let client = harness.client.clone();
            let thread = open_thread(&cx, true, &harness.dir.0).await?;
            let stop = bang_then_cancel(&cx, &thread, &thread, "!sleep 30".into(), || {
                client.lock().unwrap().asked(started)
            })
            .await?;
            Ok(stop)
        })
        .await;
        assert_eq!(stop, StopReason::Cancelled, "{started}");
        let client = harness.client.lock().unwrap();
        // The wait request goes out before the cancel is seen, but a cancel
        // that was already in lets the kill overtake it on the wire.
        let asked = &client.terminal.asked;
        assert_eq!(asked.first(), Some(&"create"), "{asked:?}");
        assert_eq!(asked.last(), Some(&"release"), "{asked:?}");
        assert_eq!(asked.iter().filter(|ask| **ask == "kill").count(), 1);
        assert!(asked.contains(&"wait"), "{asked:?}");
        let calls = bang_calls(&client.updates);
        let kinds: Vec<&str> = calls.iter().map(|(kind, ..)| *kind).collect();
        assert_eq!(kinds, ["call", "call_update"], "{started}");
        assert_eq!(
            call_statuses(&client.updates, &calls[0].1),
            ["in_progress", "failed"],
            "{started}"
        );
        let ended = calls[1].2.as_deref().unwrap_or_default();
        assert!(ended.starts_with("Run sleep 30 · "), "{ended}");
    }
}

/// A `session/cancel` names a thread: with `!cmd` running in thread A, a cancel
/// for thread B leaves it running to its end, and a cancel for A stops it.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_cancel_for_another_thread_does_not_stop_a_bang_command() {
    let ((first, second), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let started = harness.dir.0.join("started");
        let ready = || std::fs::read_to_string(&started).is_ok_and(|text| text.ends_with('\n'));
        let (a, b) = (TempDir::new(), TempDir::new());
        let thread_a = open_thread(&cx, false, &a.0).await?;
        let thread_b = new_thread(&cx, &b.0).await?;
        let cmd = format!("!echo up > {}; sleep 1; echo finished", started.display());
        // B's cancel arrives while A's command runs.
        let first = bang_then_cancel(&cx, &thread_a, &thread_b, cmd, ready).await?;
        std::fs::remove_file(&started).unwrap();
        let cmd = format!("!echo up > {}; exec sleep 30", started.display());
        let second = bang_then_cancel(&cx, &thread_a, &thread_a, cmd, ready).await?;
        Ok((first, second))
    })
    .await;
    assert_eq!(first, StopReason::EndTurn);
    assert_eq!(second, StopReason::Cancelled);
    let client = harness.client.lock().unwrap();
    let calls = bang_calls(&client.updates);
    let ids: Vec<&String> = calls
        .iter()
        .filter(|(kind, ..)| *kind == "call")
        .map(|(_, id, _)| id)
        .collect();
    assert_eq!(ids.len(), 2);
    assert_eq!(
        call_statuses(&client.updates, ids[0]),
        ["in_progress", "completed"]
    );
    assert_eq!(
        call_statuses(&client.updates, ids[1]),
        ["in_progress", "failed"]
    );
}

/// Send `text` as thread `session`'s prompt now, and give the future of how it
/// ends.
fn send_prompt(
    cx: &ConnectionTo<Agent>,
    session: &SessionId,
    text: String,
) -> impl std::future::Future<Output = Result<StopReason>> {
    let response = cx
        .send_request(PromptRequest::new(
            session.clone(),
            vec![ContentBlock::Text(TextContent::new(text))],
        ))
        .block_task();
    async move { Ok(response.await?.stop_reason) }
}

/// Wait, polling, until `ready`; a scenario that never gets there fails here
/// and not at the end of the 10 seconds it runs in.
async fn until(what: &str, ready: impl Fn() -> bool) {
    let waited = tokio::time::timeout(Duration::from_secs(5), async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(waited.is_ok(), "never got to: {what}");
}

/// A `!cmd` that has begun when `started` exists and ends when `release` does.
fn held_command(started: &Path, release: &Path) -> String {
    format!(
        "!echo up > {}; while [ ! -e {} ]; do sleep 0.02; done",
        started.display(),
        release.display()
    )
}

/// How `prompt` ended, within a budget a hung one does not outlast.
async fn ends(prompt: impl std::future::Future<Output = Result<StopReason>>) -> StopReason {
    tokio::time::timeout(Duration::from_secs(5), prompt)
        .await
        .expect("the prompt ends")
        .expect("the prompt is answered")
}

/// A `session/cancel` for a thread whose prompt waits behind another thread's
/// `!cmd` ends that prompt `cancelled` at once, with A's command still
/// running, and it never runs: no command, no call, and A ends as it would.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_cancel_ends_a_queued_prompt_without_running_it() {
    let ((a, b), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let dir = &harness.dir.0;
        let (started, release) = (dir.join("started"), dir.join("release"));
        let thread_a = open_thread(&cx, false, dir).await?;
        let thread_b = new_thread(&cx, dir).await?;
        let a = send_prompt(&cx, &thread_a, held_command(&started, &release));
        until("A's command runs", || started.exists()).await;
        let b = send_prompt(
            &cx,
            &thread_b,
            format!("!touch {}", dir.join("b-ran").display()),
        );
        until("B waits", || harness.state.queued_prompts() == 1).await;
        cx.send_notification(CancelNotification::new(thread_b))?;
        // A's command is held until `release`, so B ends before A does or
        // not within the bound.
        let b = ends(b).await;
        std::fs::write(&release, "").unwrap();
        Ok((ends(a).await, b))
    })
    .await;
    assert_eq!(b, StopReason::Cancelled);
    assert_eq!(a, StopReason::EndTurn);
    assert!(!harness.dir.0.join("b-ran").exists(), "B never ran");
    let client = harness.client.lock().unwrap();
    let kinds: Vec<&str> = bang_calls(&client.updates)
        .iter()
        .map(|(kind, ..)| *kind)
        .collect();
    assert_eq!(kinds, ["call", "call_update"], "A's call alone");
    assert_eq!(harness.state.queued_prompts(), 0);
}

/// A cancel lasts as long as the wait it came in. After one, B's next prompt
/// queues and runs like any other, and the boot's notices, which the cancelled
/// prompt did not take, are shown by the one that runs.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_cancel_does_not_carry_over_to_the_next_prompt() {
    let (texts, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let dir = &harness.dir.0;
        let (started, release) = (dir.join("started"), dir.join("release"));
        let thread_a = open_thread(&cx, false, dir).await?;
        let thread_b = new_thread(&cx, dir).await?;
        let a = send_prompt(&cx, &thread_a, held_command(&started, &release));
        until("A's command runs", || started.exists()).await;
        harness
            .state
            .set_startup_notices(vec!["a boot notice".into()]);
        let touch = format!("!touch {}", dir.join("b-ran").display());
        let first = send_prompt(&cx, &thread_b, touch.clone());
        until("B waits", || harness.state.queued_prompts() == 1).await;
        cx.send_notification(CancelNotification::new(thread_b.clone()))?;
        assert_eq!(ends(first).await, StopReason::Cancelled);
        let seen = message_texts(&harness.client.lock().unwrap().updates);
        let second = send_prompt(&cx, &thread_b, touch);
        until("B waits again", || harness.state.queued_prompts() == 1).await;
        std::fs::write(&release, "").unwrap();
        assert_eq!(ends(a).await, StopReason::EndTurn);
        assert_eq!(ends(second).await, StopReason::EndTurn);
        Ok(seen)
    })
    .await;
    assert!(texts.is_empty(), "the cancelled prompt showed {texts:?}");
    assert!(harness.dir.0.join("b-ran").exists(), "the new prompt ran");
    let shown = message_texts(&harness.client.lock().unwrap().updates);
    assert_eq!(shown, ["a boot notice\n\n"], "once, by the prompt that ran");
}

/// A cancel for a thread with nothing running and nothing queued does nothing,
/// and is not kept for a prompt that comes later: not when the agent is idle,
/// nor when only another thread's prompt runs.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_cancel_with_nothing_queued_is_not_kept() {
    let ((idle, busy), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let dir = &harness.dir.0;
        let (started, release) = (dir.join("started"), dir.join("release"));
        let thread_a = open_thread(&cx, false, dir).await?;
        let thread_b = new_thread(&cx, dir).await?;
        let touch = |name: &str| format!("!touch {}", dir.join(name).display());
        cx.send_notification(CancelNotification::new(thread_b.clone()))?;
        let idle = ends(send_prompt(&cx, &thread_b, touch("idle"))).await;
        let a = send_prompt(&cx, &thread_a, held_command(&started, &release));
        until("A's command runs", || started.exists()).await;
        cx.send_notification(CancelNotification::new(thread_b.clone()))?;
        let busy = send_prompt(&cx, &thread_b, touch("busy"));
        until("B waits", || harness.state.queued_prompts() == 1).await;
        std::fs::write(&release, "").unwrap();
        assert_eq!(ends(a).await, StopReason::EndTurn);
        Ok((idle, ends(busy).await))
    })
    .await;
    assert_eq!((idle, busy), (StopReason::EndTurn, StopReason::EndTurn));
    assert!(harness.dir.0.join("idle").exists());
    assert!(harness.dir.0.join("busy").exists());
}

/// A `session/cancel` sent right behind its prompt, before anything has
/// polled the server to see it queued, still finds the prompt: the request
/// handler queues it as the request arrives. Both with nothing running and
/// with A's `!cmd` running, B ends `cancelled` and never runs.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_cancel_right_behind_its_prompt_still_cancels_it() {
    let ((idle, busy, a), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let dir = &harness.dir.0;
        let (started, release) = (dir.join("started"), dir.join("release"));
        let thread_a = open_thread(&cx, false, dir).await?;
        let thread_b = new_thread(&cx, dir).await?;
        let touch = |name: &str| format!("!touch {}", dir.join(name).display());
        let idle = send_prompt(&cx, &thread_b, touch("idle"));
        cx.send_notification(CancelNotification::new(thread_b.clone()))?;
        let idle = ends(idle).await;
        let a = send_prompt(&cx, &thread_a, held_command(&started, &release));
        until("A's command runs", || started.exists()).await;
        let busy = send_prompt(&cx, &thread_b, touch("busy"));
        cx.send_notification(CancelNotification::new(thread_b))?;
        let busy = ends(busy).await;
        std::fs::write(&release, "").unwrap();
        Ok((idle, busy, ends(a).await))
    })
    .await;
    assert_eq!(
        (idle, busy, a),
        (
            StopReason::Cancelled,
            StopReason::Cancelled,
            StopReason::EndTurn
        )
    );
    assert!(!harness.dir.0.join("idle").exists(), "B never ran");
    assert!(!harness.dir.0.join("busy").exists(), "B never ran");
}

/// A cancel names a thread: of two prompts queued behind A's `!cmd`, from B
/// and from C, the one for B is skipped and C's runs in its turn.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_cancel_skips_only_the_queued_prompt_of_its_thread() {
    let ((a, b, c), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let dir = &harness.dir.0;
        let (started, release) = (dir.join("started"), dir.join("release"));
        let thread_a = open_thread(&cx, false, dir).await?;
        let thread_b = new_thread(&cx, dir).await?;
        let thread_c = new_thread(&cx, dir).await?;
        let a = send_prompt(&cx, &thread_a, held_command(&started, &release));
        until("A's command runs", || started.exists()).await;
        let touch = |name: &str| format!("!touch {}", dir.join(name).display());
        let b = send_prompt(&cx, &thread_b, touch("b-ran"));
        until("B waits", || harness.state.queued_prompts() == 1).await;
        let c = send_prompt(&cx, &thread_c, touch("c-ran"));
        until("C waits", || harness.state.queued_prompts() == 2).await;
        cx.send_notification(CancelNotification::new(thread_b))?;
        let b = ends(b).await;
        std::fs::write(&release, "").unwrap();
        Ok((ends(a).await, b, ends(c).await))
    })
    .await;
    assert_eq!(
        (a, b, c),
        (
            StopReason::EndTurn,
            StopReason::Cancelled,
            StopReason::EndTurn
        )
    );
    assert!(!harness.dir.0.join("b-ran").exists(), "B never ran");
    assert!(harness.dir.0.join("c-ran").exists(), "C ran in its turn");
}

/// Hold a prompt of `thread` after it started and before its first step, send
/// `session/cancel` for the thread there, wait until the server has handled it
/// (its `Cancel` is at the agent), then let the prompt go on. Gives how the
/// prompt ended.
async fn cancelled_before_its_first_step(
    cx: &ConnectionTo<Agent>,
    harness: &Harness,
    thread: &SessionId,
    text: String,
) -> Result<StopReason> {
    let held = harness.state.before_first_step.lock().await;
    let prompt = send_prompt(cx, thread, text);
    until("the prompt starts", || {
        harness.state.running_thread().as_ref() == Some(thread)
    })
    .await;
    let before = harness.seen.lock().unwrap().cancels;
    cx.send_notification(CancelNotification::new(thread.clone()))?;
    until("the cancel reaches the agent", || {
        harness.seen.lock().unwrap().cancels > before
    })
    .await;
    drop(held);
    Ok(ends(prompt).await)
}

/// A `session/cancel` that finds the prompt running but before its first step
/// ends it `cancelled` with nothing started: no `Chat` sent to the agent, no
/// `!cmd` run (in the editor's terminal or by the fallback), no `/aside` asked,
/// no `/compact` or `/clear` sent to the agent.
#[tokio::test]
async fn a_cancel_before_the_first_step_starts_nothing() {
    for terminal in [false, true] {
        let (stops, harness) = run("allow", Some("openai:alpha"), async move |cx, harness| {
            let dir = &harness.dir.0;
            let thread = open_thread(&cx, terminal, dir).await?;
            let mut stops = Vec::new();
            for text in [
                "say hi".to_string(),
                format!("!touch {}", dir.join("ran").display()),
                "/aside why?".to_string(),
                "/compact".to_string(),
                "/clear".to_string(),
            ] {
                stops.push(cancelled_before_its_first_step(&cx, harness, &thread, text).await?);
            }
            Ok(stops)
        })
        .await;
        assert_eq!(stops, [StopReason::Cancelled; 5], "terminal: {terminal}");
        assert!(!harness.dir.0.join("ran").exists(), "terminal: {terminal}");
        let seen = harness.seen.lock().unwrap();
        assert!(seen.chats.is_empty(), "{:?}", seen.chats);
        assert_eq!(seen.cancels, 5, "one for each prompt");
        assert!(seen.slashes.is_empty(), "{:?}", seen.slashes);
        let client = harness.client.lock().unwrap();
        assert!(
            client.terminal.asked.is_empty(),
            "{:?}",
            client.terminal.asked
        );
        assert!(bang_calls(&client.updates).is_empty(), "no call is shown");
        assert!(message_texts(&client.updates).is_empty());
    }
}

/// A cancel that comes after the first step keeps its path: the `Chat` is at
/// the agent and the turn stops on the agent's `Cancel`.
#[tokio::test]
async fn a_cancel_after_the_chat_still_stops_the_turn() {
    let (stop, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let thread = open_thread(&cx, false, &harness.dir.0).await?;
        let prompt = send_prompt(&cx, &thread, HELD_TURN_PROMPT.to_string());
        until("the turn runs", || {
            !harness.seen.lock().unwrap().chats.is_empty()
        })
        .await;
        cx.send_notification(CancelNotification::new(thread))?;
        Ok(ends(prompt).await)
    })
    .await;
    assert_eq!(stop, StopReason::Cancelled);
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.chats, [HELD_TURN_PROMPT]);
    assert_eq!(seen.cancels, 1);
}

/// A `!cmd` runs in the folder of its own thread: with two threads open, the
/// one opened last does not take the other's commands.
#[tokio::test]
async fn a_bang_command_runs_in_the_folder_of_its_own_thread() {
    let (wanted, harness) = run("allow", Some("openai:alpha"), async |cx, _| {
        let (first_dir, second_dir) = (TempDir::new(), TempDir::new());
        let first = initialize_and_open(&cx, &first_dir.0).await?;
        cx.send_request(NewSessionRequest::new(second_dir.0.clone()))
            .block_task()
            .await?;
        cx.send_request(PromptRequest::new(
            first,
            vec![ContentBlock::Text(TextContent::new("!pwd".to_string()))],
        ))
        .block_task()
        .await?;
        Ok(first_dir.0.canonicalize().unwrap())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let shown: Vec<String> = client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::ToolCallUpdate(update) => update
                .fields
                .content
                .iter()
                .flatten()
                .find_map(|content| match content {
                    ToolCallContent::Content(content) => match &content.content {
                        ContentBlock::Text(text) => Some(text.text.trim_end().to_string()),
                        _ => None,
                    },
                    _ => None,
                }),
            _ => None,
        })
        .collect();
    assert_eq!(shown, [wanted.to_string_lossy().into_owned()]);
}

#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_new_session_carries_a_persistent_id_and_the_pickers() {
    let (session, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        let response = cx
            .send_request(NewSessionRequest::new(harness.dir.0.clone()))
            .block_task()
            .await?;
        Ok((sid, response))
    })
    .await;
    let (sid, response) = session;
    assert_eq!(
        sid.0.as_ref(),
        RESERVED_ID,
        "the id the agent will save under"
    );
    let ids: Vec<String> = response
        .config_options
        .unwrap_or_default()
        .iter()
        .map(|o| o.id.0.to_string())
        .collect();
    assert_eq!(ids, ["mode", "model", "effort", "profile"]);
    assert!(response.modes.is_some());
    drop(harness);
}

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn the_clients_permission_answer_reaches_the_waiting_request() {
    for (decision, allowed, status) in [
        ("allow", ApprovalAnswer::AllowOnce, "completed"),
        (
            "allow_session",
            ApprovalAnswer::AllowForSession,
            "completed",
        ),
    ] {
        let (stop, harness) = run(decision, Some("openai:alpha"), async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            let response = cx
                .send_request(PromptRequest::new(
                    sid,
                    vec![ContentBlock::Text(TextContent::new(
                        "run echo hi".to_string(),
                    ))],
                ))
                .block_task()
                .await?;
            Ok(response.stop_reason)
        })
        .await;
        assert_eq!(stop, StopReason::EndTurn, "{decision}");
        let seen = harness.seen.lock().unwrap();
        assert_eq!(
            seen.approvals,
            [allowed],
            "{decision}: the agent got the client's decision"
        );
        assert_eq!(seen.stops_after_deny, 0, "{decision}: an allow runs on");
        let client = harness.client.lock().unwrap();
        assert_eq!(client.permission_requests.len(), 1, "{decision}");
        assert_eq!(
            permission_options(&client.permission_requests[0]),
            card_choices(),
            "{decision}"
        );
        let kinds = update_kinds(&client.updates);
        assert!(
            kinds.contains(&"call") && kinds.contains(&"call_update") && kinds.contains(&"agent"),
            "{decision}: {kinds:?}"
        );
        // The call reads as the TUI's step row does: its verb and target,
        // never the tool's id; so does the permission request.
        let titles: Vec<&str> = client
            .updates
            .iter()
            .filter_map(|u| match u {
                SessionUpdate::ToolCall(call) => Some(call.title.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(titles, ["Run echo hi"], "{decision}");
        // Announced with its request, run on the answer, then done: one
        // entry, in order, though its start came after the request.
        assert_eq!(
            call_statuses(&client.updates, "call_1"),
            [json!("pending"), json!("in_progress"), json!(status)],
            "{decision}"
        );
        assert_eq!(
            client.permission_requests[0]
                .tool_call
                .fields
                .title
                .as_deref(),
            Some("Run echo hi"),
            "{decision}"
        );
        let text_of = |chunk: &ContentChunk| match &chunk.content {
            ContentBlock::Text(text) => Some(text.text.clone()),
            _ => None,
        };
        let messages: Vec<String> = client
            .updates
            .iter()
            .filter_map(|u| match u {
                SessionUpdate::AgentMessageChunk(chunk) => text_of(chunk),
                _ => None,
            })
            .collect();
        assert_eq!(
            messages,
            ["Let me run it.", "The command printed hi."],
            "{decision}: each segment arrives whole, and the draft is not a message"
        );
        let first = |kind: &str| kinds.iter().position(|k| *k == kind);
        assert!(
            first("agent") < first("call"),
            "{decision}: the text before the call precedes it: {kinds:?}"
        );
        let thoughts: Vec<String> = client
            .updates
            .iter()
            .filter_map(|u| match u {
                SessionUpdate::AgentThoughtChunk(chunk) => text_of(chunk),
                _ => None,
            })
            .collect();
        assert_eq!(
            thoughts[0],
            "\n↻ grounding rejected this draft: say what it printed\n\nIt printed something.\n",
            "{decision}: the rejected draft reaches the editor as a thought"
        );
        // The turn footer is the turn's last thought (§9.8), after the
        // answer, and says the turn's one step first, as the TUI's does:
        // `1 step · <time> · 1 in · 1 out`.
        assert_eq!(thoughts.len(), 2, "{decision}: {thoughts:?}");
        assert!(
            thoughts[1].starts_with("1 step · ") && thoughts[1].ends_with(" · 1 in · 1 out"),
            "{decision}: {thoughts:?}"
        );
        let footer = kinds.iter().rposition(|kind| *kind == "thought");
        let answer = kinds.iter().rposition(|kind| *kind == "agent");
        assert!(
            answer < footer,
            "{decision}: the footer follows the answer: {kinds:?}"
        );
        let last_status = client.updates.iter().rev().find_map(|u| match u {
            SessionUpdate::ToolCallUpdate(update) => update.fields.status,
            _ => None,
        });
        assert_eq!(
            serde_json::to_value(last_status).unwrap(),
            json!(status),
            "{decision}"
        );
    }
}

/// The options a permission request offers: id, label, kind.
fn permission_options(
    request: &RequestPermissionRequest,
) -> Vec<(String, String, serde_json::Value)> {
    request
        .options
        .iter()
        .map(|option| {
            (
                option.option_id.0.to_string(),
                option.name.clone(),
                serde_json::to_value(option.kind).unwrap(),
            )
        })
        .collect()
}

/// The question card's three choices (§9.11), in its words: once, this
/// session (the rule the request named), or deny and say why.
fn card_choices() -> Vec<(String, String, serde_json::Value)> {
    vec![
        ("allow".into(), "Allow once".into(), json!("allow_once")),
        (
            "allow_session".into(),
            "Allow echo hi for this session".into(),
            json!("allow_always"),
        ),
        (
            "reject".into(),
            "Deny, and tell Lulu why".into(),
            json!("reject_once"),
        ),
    ]
}

/// A reject is the card's `Deny, and tell Lulu why`: the agent gets the
/// deny, then a stop, and the prompt ends cancelled with no answer, so the
/// user says why next. That next prompt runs a turn of its own.
#[tokio::test]
async fn a_reject_denies_the_call_and_stops_the_turn() {
    let ((first, next), harness) = run("reject", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        let first = cx
            .send_request(PromptRequest::new(
                sid.clone(),
                vec![ContentBlock::Text(TextContent::new("run echo hi"))],
            ))
            .block_task()
            .await?;
        let next = cx
            .send_request(PromptRequest::new(
                sid,
                vec![ContentBlock::Text(TextContent::new("/retry"))],
            ))
            .block_task()
            .await?;
        Ok((first.stop_reason, next.stop_reason))
    })
    .await;
    assert_eq!(first, StopReason::Cancelled);
    assert_eq!(next, StopReason::EndTurn);
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.approvals, [ApprovalAnswer::Deny]);
    assert_eq!(seen.stops_after_deny, 1, "the deny is followed by a stop");
    assert_eq!(seen.retries.len(), 1);
    let client = harness.client.lock().unwrap();
    assert_eq!(
        permission_options(&client.permission_requests[0]),
        card_choices()
    );
    let messages: Vec<String> = client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentMessageChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) => Some(text.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(
        messages,
        ["Let me run it.", "Answered on the retry."],
        "the stopped turn sends no answer, and the next prompt gets its own"
    );
    // The denied call is announced with its request and settled by the
    // answer, so the editor's entry does not stay pending; its start,
    // which came after the request, does not run it again.
    assert_eq!(
        call_statuses(&client.updates, "call_1"),
        [json!("pending"), json!("failed")]
    );
    let denied = client.updates.iter().any(|update| {
        matches!(update, SessionUpdate::ToolCallUpdate(update)
            if update.tool_call_id.0.as_ref() == "call_1"
                && serde_json::to_string(&update.fields)
                    .is_ok_and(|fields| fields.contains(agent::present::STEP_DENIED)))
    });
    assert!(denied, "the deny says why, as the TUI's step does");
}

/// A call no session rule covers (a compound command) is offered once or
/// no, never "for this session", as in the TUI.
#[tokio::test]
async fn a_call_no_rule_covers_offers_no_session_option() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        cx.send_request(PromptRequest::new(
            sid,
            vec![ContentBlock::Text(TextContent::new(COMPOUND_PROMPT))],
        ))
        .block_task()
        .await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let ids: Vec<String> = client.permission_requests[0]
        .options
        .iter()
        .map(|option| option.option_id.0.to_string())
        .collect();
    assert_eq!(ids, ["allow", "reject"]);
    assert_eq!(
        harness.seen.lock().unwrap().approvals,
        [ApprovalAnswer::AllowOnce]
    );
}

/// A call the gate judged risky reaches the editor with a line under it for
/// each finding, as the TUI's card words them, and offers no session option.
#[tokio::test]
async fn a_risky_call_shows_its_findings_to_the_editor() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        cx.send_request(PromptRequest::new(
            sid,
            vec![ContentBlock::Text(TextContent::new(RISKY_PROMPT))],
        ))
        .block_task()
        .await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let request = &client.permission_requests[0];
    let ids: Vec<String> = request
        .options
        .iter()
        .map(|option| option.option_id.0.to_string())
        .collect();
    assert_eq!(ids, ["allow", "reject"]);
    let content = serde_json::to_value(&request.tool_call.fields.content).unwrap();
    assert_eq!(
        content,
        json!([{
            "type": "content",
            "content": {"type": "text", "text": "deletes your home directory · ~"}
        }])
    );
}

#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn text_held_back_before_a_run_error_still_reaches_the_editor() {
    let (stop, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        let response = cx
            .send_request(PromptRequest::new(
                sid,
                vec![ContentBlock::Text(TextContent::new(
                    FAILING_PROMPT.to_string(),
                ))],
            ))
            .block_task()
            .await?;
        Ok(response.stop_reason)
    })
    .await;
    assert_eq!(stop, StopReason::EndTurn);
    let client = harness.client.lock().unwrap();
    let messages: Vec<String> = client
        .updates
        .iter()
        .filter_map(|u| match u {
            SessionUpdate::AgentMessageChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) => Some(text.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    // The TUI's problem block (§9.10): glyph and title, the cause, the way
    // forward in commands.
    assert_eq!(
        messages,
        [
            "Half an answer",
            "✗ The turn failed\nModel unreachable.\n/retry try again · /model change provider"
        ]
    );
    let title = agent::present::Problem::Failed.title();
    assert!(messages[1].starts_with(&format!("✗ {title}\n")));
}

/// An incomplete turn's narration reaches the editor as a thought, the one
/// message is the shared notice, and a reply cut off at the length limit
/// ends the prompt `max_tokens`.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn an_incomplete_turn_shows_the_notice_not_its_narration() {
    for (text, reason, recovery_spent) in INCOMPLETE_PROMPTS {
        let (stop, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            let response = cx
                .send_request(PromptRequest::new(
                    sid,
                    vec![ContentBlock::Text(TextContent::new(text.to_string()))],
                ))
                .block_task()
                .await?;
            Ok(response.stop_reason)
        })
        .await;
        let expected = if reason == agent::IncompleteReason::MaxTokens {
            StopReason::MaxTokens
        } else {
            StopReason::EndTurn
        };
        assert_eq!(stop, expected, "{text}");
        let client = harness.client.lock().unwrap();
        let text_of = |block: &ContentBlock| match block {
            ContentBlock::Text(text) => Some(text.text.clone()),
            _ => None,
        };
        let messages: Vec<String> = client
            .updates
            .iter()
            .filter_map(|u| match u {
                SessionUpdate::AgentMessageChunk(chunk) => text_of(&chunk.content),
                _ => None,
            })
            .collect();
        // The TUI's problem block (§9.10): `▲` and the title, the cause,
        // then the way forward, which resumes only on a first stall.
        let ending = agent::TurnIncomplete {
            reason,
            promised: "Let me read the rest:".to_string(),
            recovery_spent,
        };
        let way = if recovery_spent {
            "/retry start over · /model try another model"
        } else {
            "send a message to resume · /retry start over · /model try another model"
        };
        assert_eq!(
            messages,
            [format!(
                "▲ {}\n{}\n{way}",
                ending.title(),
                agent::present::sentence(&ending.detail())
            )],
            "{text}: the problem is the only message"
        );
        assert_eq!(
            messages[0].starts_with("▲ Stopped again"),
            recovery_spent,
            "{text}: only the second strike gives up: {messages:?}"
        );
        let thoughts: Vec<String> = client
            .updates
            .iter()
            .filter_map(|u| match u {
                SessionUpdate::AgentThoughtChunk(chunk) => text_of(&chunk.content),
                _ => None,
            })
            .collect();
        assert_eq!(thoughts.len(), 3, "{text}: {thoughts:?}");
        assert_eq!(thoughts[0], "Let me read the rest:", "{text}");
        assert_eq!(thoughts[1], "hmm", "{text}: the thought held behind it");
        assert!(
            thoughts[2].ends_with(" · 1 in · 1 out"),
            "{text}: the footer"
        );
        let kinds = update_kinds(&client.updates);
        // The held thought follows its narration and comes before the
        // problem, not after it.
        let shown: Vec<_> = kinds
            .iter()
            .filter(|kind| matches!(**kind, "thought" | "agent"))
            .collect();
        assert_eq!(
            shown[..3],
            [&"thought", &"thought", &"agent"],
            "{text}: {kinds:?}"
        );
        let footer = kinds.iter().rposition(|kind| *kind == "thought");
        let problem = kinds.iter().rposition(|kind| *kind == "agent");
        assert!(
            problem < footer,
            "{text}: the footer follows the problem: {kinds:?}"
        );
    }
}

/// Every chunk of a live turn names its message (`messageId`): the pieces
/// of one thought share it, and the answer, each thought and the footer are
/// messages of their own.
#[tokio::test]
async fn a_live_turns_chunks_name_their_messages() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, MESSAGES_PROMPT).await
    })
    .await;
    let client = harness.client.lock().unwrap();
    let chunks = chunk_messages(&client.updates);
    let texts: Vec<(&str, &str)> = chunks
        .iter()
        .map(|(kind, text, _)| (*kind, text.as_str()))
        .collect();
    assert_eq!(
        texts[..6],
        [
            ("thought", "Where "),
            ("thought", "is it?"),
            ("agent", "Let me read it."),
            ("thought", "There "),
            ("thought", "it is."),
            ("agent", "It returns 42."),
        ],
        "{texts:?}"
    );
    assert_eq!(chunks.len(), 7, "and the footer: {texts:?}");
    let ids: Vec<&str> = chunks
        .iter()
        .map(|(kind, text, id)| {
            id.as_deref()
                .unwrap_or_else(|| panic!("{kind} {text:?} has no message id"))
        })
        .collect();
    assert_eq!(ids[0], ids[1], "one thought, streamed in pieces");
    assert_eq!(ids[3], ids[4], "one thought, streamed in pieces");
    let messages: std::collections::HashSet<&str> = ids.iter().copied().collect();
    assert_eq!(
        messages.len(),
        5,
        "two thoughts, two texts and the footer: {ids:?}"
    );
}

#[tokio::test]
async fn a_mentioned_file_reaches_the_agent_as_an_at_reference() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        cx.send_request(PromptRequest::new(
            sid,
            vec![
                ContentBlock::Resource(EmbeddedResource::new(
                    EmbeddedResourceResource::TextResourceContents(TextResourceContents::new(
                        String::new(),
                        "file:///proj/src/lib.rs".to_string(),
                    )),
                )),
                ContentBlock::Text(TextContent::new(" explain".to_string())),
            ],
        ))
        .block_task()
        .await?;
        Ok(())
    })
    .await;
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.chats, ["@/proj/src/lib.rs\n explain"]);
}

/// The model's own history cannot tell a guard's refusal from a failed call;
/// the session's trace record can. Reopening a session replays a call the
/// record names as held as the live turn showed it (completed, `held by
/// lulu`, lulu's notice), and a call it does not name as the failure it was.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_reopened_session_shows_a_held_call_as_held() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        use agent::turn::trace::RecordWriter;
        let cwd = harness.dir.0.clone();
        let refusal = agent::capabilities_core::error_envelope("repeated call: not run again");
        let call = |id: &str, path: &str| Part::ToolCall {
            id: id.into(),
            name: "read".into(),
            args: json!({ "path": path }),
        };
        let result = |id: &str| Part::ToolResult {
            call_id: id.into(),
            content: refusal.clone().into(),
        };
        let messages = vec![
            Message::user("read it again"),
            Message::new(
                Role::Assistant,
                vec![call("held", "a.rs"), call("failed", "b.rs")],
            ),
            Message::new(Role::User, vec![result("held"), result("failed")]),
            Message::new(
                Role::Assistant,
                vec![Part::Text {
                    content: "Done.".into(),
                }],
            ),
        ];
        // The record the run wrote of that turn: the first call held back.
        let mut turn = agent::turn::Transcript::new();
        turn.begin(Some(agent::turn::UserMessage {
            text: "read it again".to_string(),
            verb_len: None,
        }));
        for (id, path, held) in [
            ("held", "a.rs", Some(agent::Held::Repeated)),
            ("failed", "b.rs", None),
        ] {
            let args = json!({ "path": path });
            turn.apply(&AgentEvent::ToolStart {
                label: agent::capabilities_core::tool_label("read", &args),
                name: "read".to_string(),
                args,
                call_id: id.to_string(),
            });
            turn.apply(&AgentEvent::ToolEnd {
                call_id: id.to_string(),
                result: refusal.clone(),
                held,
            });
        }
        turn.apply(&AgentEvent::TextDelta {
            data: "Done.".to_string(),
        });
        turn.apply(&AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        });
        turn.apply(&AgentEvent::TurnIdle);
        let lines = RecordWriter::new(None).turn_lines(&turn, 0, "r1");
        assert!(!lines.is_empty(), "the turn is recorded");
        let id = harness
            .store
            .reserve_session_id(&cwd)
            .await
            .map_err(|e| util::internal_error(e.to_string()))?;
        harness
            .store
            .save_transcript(&id, &messages, "openai:alpha", &cwd.to_string_lossy())
            .await
            .map_err(|e| util::internal_error(e.to_string()))?;
        harness
            .store
            .append_trace(&id, lines)
            .await
            .map_err(|e| util::internal_error(e.to_string()))?;
        cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
            .block_task()
            .await?;
        cx.send_request(LoadSessionRequest::new(id, cwd))
            .block_task()
            .await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let ends: HashMap<_, _> = call_ends(&client).into_iter().collect();
    let held = &ends["held"];
    assert_eq!(
        serde_json::to_value(held.status).unwrap(),
        json!("completed")
    );
    assert_eq!(held.title.as_deref(), Some("Read a.rs · held by lulu"));
    assert_eq!(
        shown(held),
        [Shown::Text(agent::Held::Repeated.notice().to_string())]
    );
    assert_eq!(
        serde_json::to_value(ends["failed"].status).unwrap(),
        json!("failed"),
        "a call the record does not name stays the failure it was"
    );
}

/// A session whose record keeps what its turn did reopens with the turn's
/// steps: each recorded call is announced and ended in its place, between
/// your message and the answer, under an id of the replay's own, and every
/// chunk names its message.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_reopened_session_replays_its_recorded_steps_as_calls() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        use agent::turn::trace::RecordWriter;
        let cwd = harness.dir.0.clone();
        let mut turn = agent::turn::Transcript::new();
        turn.begin(Some(agent::turn::UserMessage {
            text: "read both".to_string(),
            verb_len: None,
        }));
        for (path, result) in [
            ("a.rs", json!({ "code": "ok", "summary": "FILE a.rs" })),
            ("b.rs", json!({ "code": "error", "error": "no such file" })),
        ] {
            let args = json!({ "path": path });
            // The model gave both calls one id; the replay must not.
            turn.apply(&AgentEvent::ToolStart {
                label: agent::capabilities_core::tool_label("read", &args),
                name: "read".to_string(),
                args,
                call_id: "call_0".to_string(),
            });
            turn.apply(&AgentEvent::ToolEnd {
                call_id: "call_0".to_string(),
                result: result.to_string(),
                held: None,
            });
        }
        turn.apply(&AgentEvent::TextDelta {
            data: "One of them.".to_string(),
        });
        turn.apply(&AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        });
        turn.apply(&AgentEvent::TurnIdle);
        let lines = RecordWriter::new(None).turn_lines(&turn, 0, "r1");
        let mut messages = vec![
            Message::user("read both"),
            Message::assistant_text("One of them."),
        ];
        for message in &mut messages {
            message.run_id = Some("r1".into());
        }
        let id = harness
            .store
            .reserve_session_id(&cwd)
            .await
            .map_err(|e| util::internal_error(e.to_string()))?;
        harness
            .store
            .save_transcript(&id, &messages, "openai:alpha", &cwd.to_string_lossy())
            .await
            .map_err(|e| util::internal_error(e.to_string()))?;
        harness
            .store
            .append_trace(&id, lines)
            .await
            .map_err(|e| util::internal_error(e.to_string()))?;
        cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
            .block_task()
            .await?;
        cx.send_request(LoadSessionRequest::new(id, cwd))
            .block_task()
            .await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let shown: Vec<&str> = update_kinds(&client.updates)
        .into_iter()
        .filter(|kind| *kind != "commands")
        .collect();
    assert_eq!(
        shown,
        [
            "user",
            "call",
            "call_update",
            "call",
            "call_update",
            "agent",
            "thought"
        ],
        "your message, the steps, the answer, the footer"
    );
    let ids = ["lulu-saved-r1-call-1", "lulu-saved-r1-call-2"];
    assert_eq!(
        call_statuses(&client.updates, ids[0]),
        [json!("in_progress"), json!("completed")]
    );
    assert_eq!(
        call_statuses(&client.updates, ids[1]),
        [json!("in_progress"), json!("failed")]
    );
    let chunks = chunk_messages(&client.updates);
    let named: Vec<Option<&str>> = chunks.iter().map(|(.., id)| id.as_deref()).collect();
    assert_eq!(
        named,
        [
            Some("lulu-saved-r1-you"),
            Some("lulu-saved-r1-1"),
            Some("lulu-saved-r1-2")
        ],
        "{chunks:?}"
    );
    assert_eq!(chunks[1].1, "One of them.");
    assert!(chunks[2].1.starts_with("2 steps · "), "{chunks:?}");
}

#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_saved_session_is_listed_and_reopens_with_its_transcript() {
    let (listed, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let cwd = harness.dir.0.clone();
        let messages = vec![
            Message::user("what does add return?"),
            Message::new(
                Role::Assistant,
                vec![Part::Text {
                    content: "42".into(),
                }],
            ),
        ];
        let id = harness
            .store
            .reserve_session_id(&cwd)
            .await
            .map_err(|e| util::internal_error(e.to_string()))?;
        harness
            .store
            .save_transcript(&id, &messages, "openai:alpha", &cwd.to_string_lossy())
            .await
            .map_err(|e| util::internal_error(e.to_string()))?;
        cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
            .block_task()
            .await?;
        let listed = cx
            .send_request(ListSessionsRequest::new().cwd(cwd.clone()))
            .block_task()
            .await?;
        let loaded = cx
            .send_request(LoadSessionRequest::new(id.clone(), cwd))
            .block_task()
            .await?;
        assert!(loaded.config_options.is_some());
        Ok((listed, id))
    })
    .await;
    let (listed, id) = listed;
    assert_eq!(listed.sessions.len(), 1);
    assert_eq!(listed.sessions[0].session_id.0.as_ref(), id);
    assert_eq!(
        listed.sessions[0].title.as_deref(),
        Some("what does add return?")
    );
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.loaded, [id]);
    let client = harness.client.lock().unwrap();
    let kinds = update_kinds(&client.updates);
    assert_eq!(
        &kinds[..3],
        ["agent", "user", "agent"],
        "the notice, then the transcript: {kinds:?}"
    );
    // A turn saved without a record of its steps is the words alone, under
    // the notice the TUI and the app give such turns: a message (an editor
    // folds a thought), before the turns it is about.
    assert!(
        matches!(
            &client.updates[0],
            SessionUpdate::AgentMessageChunk(chunk)
                if matches!(&chunk.content, ContentBlock::Text(text)
                    if text.text == agent::present::UNRECORDED)
        ),
        "{:?}",
        client.updates[0]
    );
}

/// An editor reopening the thread of an archived conversation (`session/load`)
/// takes it out of the archive, and is told in the agent's words.
#[tokio::test]
async fn reopening_an_archived_session_says_it_was_restored() {
    let (id, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let id = saved_session(harness).await?;
        agent::sessions::archive(harness.store.as_ref(), &id, true, false).await;
        harness
            .seen
            .lock()
            .unwrap()
            .restores
            .insert(id.clone(), "Restored earlier".to_string());
        cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
            .block_task()
            .await?;
        cx.send_request(LoadSessionRequest::new(id.clone(), harness.dir.0.clone()))
            .block_task()
            .await?;
        Ok(id)
    })
    .await;
    assert_eq!(harness.seen.lock().unwrap().loaded, [id]);
    let client = harness.client.lock().unwrap();
    assert!(
        agent_messages(&client).contains(&"Restored earlier".to_string()),
        "{:?}",
        agent_messages(&client)
    );
}

/// `session/list` leaves archived sessions out, as `/resume list` does.
#[tokio::test]
async fn the_editors_session_list_leaves_archived_sessions_out() {
    let ((kept, _away, listed), _harness) =
        run("allow", Some("openai:alpha"), async |cx, harness| {
            let kept = saved_session(harness).await?;
            let away = saved_session(harness).await?;
            agent::sessions::archive(harness.store.as_ref(), &away, true, false).await;
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            let listed = cx
                .send_request(ListSessionsRequest::new().cwd(harness.dir.0.clone()))
                .block_task()
                .await?;
            Ok((kept, away, listed))
        })
        .await;
    let ids: Vec<&str> = listed
        .sessions
        .iter()
        .map(|info| info.session_id.0.as_ref())
        .collect();
    assert_eq!(ids, [kept.as_str()]);
}

/// `session/list` puts the pinned sessions first, in pin order, ahead of the
/// newer ones.
#[tokio::test]
async fn the_editors_session_list_puts_pinned_sessions_first() {
    let ((oldest, middle, newest, listed), _harness) =
        run("allow", Some("openai:alpha"), async |cx, harness| {
            let oldest = saved_session(harness).await?;
            let middle = saved_session(harness).await?;
            let newest = saved_session(harness).await?;
            agent::sessions::pin(harness.store.as_ref(), &middle, true).await;
            agent::sessions::pin(harness.store.as_ref(), &oldest, true).await;
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            let listed = cx
                .send_request(ListSessionsRequest::new().cwd(harness.dir.0.clone()))
                .block_task()
                .await?;
            Ok((oldest, middle, newest, listed))
        })
        .await;
    let ids: Vec<&str> = listed
        .sessions
        .iter()
        .map(|info| info.session_id.0.as_ref())
        .collect();
    assert_eq!(ids, [middle.as_str(), oldest.as_str(), newest.as_str()]);
}

/// A session saved in `cwd`, as the agent saves one.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn saved_in(harness: &Harness, cwd: &Path) -> Result<String> {
    std::fs::create_dir_all(cwd).map_err(|e| util::internal_error(e.to_string()))?;
    let id = harness
        .store
        .reserve_session_id(cwd)
        .await
        .map_err(|e| util::internal_error(e.to_string()))?;
    harness
        .store
        .save_transcript(
            &id,
            &[Message::user("earlier")],
            "openai:alpha",
            &cwd.to_string_lossy(),
        )
        .await
        .map_err(|e| util::internal_error(e.to_string()))?;
    Ok(id)
}

/// `session/list` for the editor's folder holds the sessions that ran in its
/// worktrees (`<folder>/.lulu/worktrees/<name>`), as the app's sidebar does,
/// and leaves another folder's out.
#[tokio::test]
async fn the_editors_session_list_holds_its_worktrees_sessions() {
    let ((in_folder, in_tree, listed), _harness) =
        run("allow", Some("openai:alpha"), async |cx, harness| {
            let folder = harness.dir.0.clone();
            let in_folder = saved_in(harness, &folder).await?;
            let in_tree = saved_in(harness, &folder.join(".lulu/worktrees/ab12cd34")).await?;
            saved_in(harness, &folder.join("elsewhere")).await?;
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            let listed = cx
                .send_request(ListSessionsRequest::new().cwd(folder))
                .block_task()
                .await?;
            Ok((in_folder, in_tree, listed))
        })
        .await;
    let mut ids: Vec<&str> = listed
        .sessions
        .iter()
        .map(|info| info.session_id.0.as_ref())
        .collect();
    ids.sort_unstable();
    let mut expected = [in_folder.as_str(), in_tree.as_str()];
    expected.sort_unstable();
    assert_eq!(ids, expected);
}

/// `git` in `dir`, as a test of a repository needs it: a committer, no signing.
fn git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.email=t@example.com",
            "-c",
            "user.name=T",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// What is different about the worktree a deleted session ran in.
#[derive(Clone, Copy, Default)]
struct Worktree {
    /// A file in it is not committed.
    dirty: bool,
    /// Another saved session ran in it.
    other_session: bool,
    /// An editor thread is open in it.
    thread_in_it: bool,
    /// Its folder is gone.
    folder_gone: bool,
    /// The agent's own workspace folder is it.
    agent_folder_in_it: bool,
    /// The session deleted is the active thread's own conversation, and the
    /// thread is open in the worktree.
    active_session: bool,
    /// Git cannot say what is changed in it: its record is corrupt.
    broken: bool,
}

/// A session deleted by `/resume delete`, and where it ran.
struct Deleted {
    harness: Harness,
    repo: PathBuf,
    folder: PathBuf,
    id: String,
}

impl Deleted {
    fn said(&self) -> String {
        all_agent_text(&self.harness.client.lock().unwrap())
    }

    fn questions(&self) -> Vec<RequestPermissionRequest> {
        self.harness
            .client
            .lock()
            .unwrap()
            .permission_requests
            .clone()
    }

    fn branches(&self) -> String {
        git(&self.repo, &["branch", "--list", "lulu/ab12cd34"])
    }
}

/// `/resume delete` of a session saved in a worktree `ab12cd34` of a real
/// repository, the editor answering with `decision`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn deleted_in_worktree(decision: &'static str, worktree: Worktree) -> Deleted {
    let (found, harness) = run(decision, Some("openai:alpha"), async move |cx, harness| {
        let repo = harness.dir.0.join("repo");
        std::fs::create_dir_all(&repo).map_err(|e| util::internal_error(e.to_string()))?;
        git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(&repo, &["add", "a.txt"]);
        git(&repo, &["commit", "-q", "-m", "one"]);
        let made = agent::worktree::add(&repo, "ab12cd34").unwrap();
        let id = if worktree.active_session {
            // The conversation the thread opens on, saved where it ran.
            harness
                .store
                .save_transcript(
                    RESERVED_ID,
                    &[Message::user("earlier")],
                    "openai:alpha",
                    &made.folder.to_string_lossy(),
                )
                .await
                .map_err(|e| util::internal_error(e.to_string()))?;
            RESERVED_ID.to_string()
        } else {
            saved_in(harness, &made.folder).await?
        };
        if worktree.other_session {
            saved_in(harness, &made.folder).await?;
        }
        if worktree.dirty {
            std::fs::write(made.folder.join("notes.txt"), "not committed\n").unwrap();
        }
        if worktree.broken {
            std::fs::write(repo.join(".git/worktrees/ab12cd34/HEAD"), "garbage\n").unwrap();
        }
        if worktree.agent_folder_in_it {
            harness.state.set_workspace_dirs(vec![made.folder.clone()]);
        }
        let opened_in = if worktree.thread_in_it || worktree.active_session {
            made.folder.clone()
        } else {
            harness.dir.0.clone()
        };
        let sid = initialize_and_open(&cx, &opened_in).await?;
        if worktree.folder_gone {
            std::fs::remove_dir_all(&made.folder).unwrap();
        }
        prompt(&cx, &sid, &format!("/resume delete {id}")).await?;
        Ok((repo, made.folder, id))
    })
    .await;
    let (repo, folder, id) = found;
    Deleted {
        harness,
        repo,
        folder,
        id,
    }
}

/// A session deleted from a clean worktree takes the worktree with it, its
/// branch kept, and says nothing about it: no second question either.
#[tokio::test]
async fn deleting_a_session_removes_its_clean_worktree_without_a_word() {
    let left = deleted_in_worktree("delete", Worktree::default()).await;
    assert!(!left.folder.exists(), "the worktree is gone");
    assert!(!left.branches().is_empty(), "its branch is kept");
    assert_eq!(left.said(), format!("Session deleted: `{}`.", left.id));
    assert_eq!(left.questions().len(), 1, "only the session's question");
}

/// A worktree with a file not committed asks the editor, the file in the
/// question's content: `Remove` takes the worktree and says so; `Keep` and a
/// closed question leave it and its file.
#[tokio::test]
async fn deleting_a_session_asks_before_removing_a_worktree_with_uncommitted_files() {
    let dirty = Worktree {
        dirty: true,
        ..Worktree::default()
    };
    for (decision, removed) in [
        ("delete_then_delete", true),
        ("delete_then_keep", false),
        ("delete_then_cancelled", false),
    ] {
        let left = deleted_in_worktree(decision, dirty).await;
        let questions = left.questions();
        assert_eq!(questions.len(), 2, "{decision}");
        let ask = &questions[1];
        assert_eq!(
            ask.tool_call.fields.title.as_deref(),
            Some(agent::present::worktree_delete_question(&left.id).as_str()),
            "{decision}"
        );
        assert_eq!(
            serde_json::to_value(ask.tool_call.fields.kind).unwrap(),
            json!("delete"),
            "{decision}"
        );
        let detail = serde_json::to_value(&ask.tool_call.fields.content).unwrap();
        assert_eq!(
            detail,
            json!([{
                "type": "content",
                "content": {
                    "type": "text",
                    "text": agent::present::worktree_uncommitted(&["?? notes.txt".to_string()])
                }
            }]),
            "{decision}"
        );
        let options: Vec<(String, String)> = ask
            .options
            .iter()
            .map(|option| (option.option_id.0.to_string(), option.name.clone()))
            .collect();
        assert_eq!(
            options,
            [
                ("delete".to_string(), "Remove".to_string()),
                ("keep".to_string(), "Keep".to_string())
            ],
            "{decision}"
        );
        assert!(!left.branches().is_empty(), "{decision}: the branch stays");
        let session_gone = format!("Session deleted: `{}`.", left.id);
        if removed {
            assert!(!left.folder.exists(), "{decision}");
            assert_eq!(
                left.said(),
                format!(
                    "{session_gone}\n\n{}",
                    agent::present::worktree_removed(Some("lulu/ab12cd34"))
                ),
                "{decision}"
            );
        } else {
            assert!(left.folder.join("notes.txt").is_file(), "{decision}");
            assert_eq!(left.said(), session_gone, "{decision}");
        }
    }
}

/// Another saved session in the worktree keeps it, and it is said.
#[tokio::test]
async fn a_worktree_another_saved_session_works_in_stays() {
    let left = deleted_in_worktree(
        "delete",
        Worktree {
            dirty: true,
            other_session: true,
            ..Worktree::default()
        },
    )
    .await;
    assert!(left.folder.join("notes.txt").is_file(), "left as it was");
    assert_eq!(
        left.said(),
        format!(
            "Session deleted: `{}`.\n\n{}",
            left.id,
            agent::present::WORKTREE_IN_USE
        )
    );
    assert_eq!(left.questions().len(), 1, "nothing more is asked");
}

/// A thread the editor opened in the worktree works in it, so it stays: the
/// session deleted is another saved one.
#[tokio::test]
async fn a_worktree_an_open_thread_works_in_stays() {
    let left = deleted_in_worktree(
        "delete",
        Worktree {
            thread_in_it: true,
            ..Worktree::default()
        },
    )
    .await;
    assert!(left.folder.is_dir(), "the thread's folder is not removed");
    assert_eq!(
        left.said(),
        format!(
            "Session deleted: `{}`.\n\n{}",
            left.id,
            agent::present::WORKTREE_IN_USE
        )
    );
}

/// The agent's own workspace folder in the worktree keeps it.
#[tokio::test]
async fn a_worktree_the_agents_workspace_folder_is_in_stays() {
    let left = deleted_in_worktree(
        "delete",
        Worktree {
            agent_folder_in_it: true,
            ..Worktree::default()
        },
    )
    .await;
    assert!(left.folder.is_dir());
    assert_eq!(
        left.said(),
        format!(
            "Session deleted: `{}`.\n\n{}",
            left.id,
            agent::present::WORKTREE_IN_USE
        )
    );
}

/// Deleting the active thread's own conversation, run in the worktree the
/// thread is open in: the thread moves to a fresh conversation in the same
/// folder, so the worktree stays; one text says both.
#[tokio::test]
async fn deleting_the_active_threads_conversation_keeps_the_worktree_it_runs_in() {
    let left = deleted_in_worktree(
        "delete",
        Worktree {
            active_session: true,
            ..Worktree::default()
        },
    )
    .await;
    assert!(left.folder.is_dir());
    assert_eq!(left.id, RESERVED_ID);
    assert_eq!(
        left.said(),
        format!(
            "Session deleted: `{RESERVED_ID}`. This thread continues in a new session: \
             `{NEXT_RESERVED_ID}`.\n\n{}",
            agent::present::WORKTREE_IN_USE
        )
    );
    assert_eq!(left.questions().len(), 1);
}

/// A second question the editor fails to answer is a `Keep`: the session is
/// deleted already, so its text is still said and the worktree stays.
#[tokio::test]
async fn a_failed_worktree_question_keeps_the_worktree_and_the_command_goes_on() {
    let left = deleted_in_worktree(
        "delete_then_error",
        Worktree {
            dirty: true,
            ..Worktree::default()
        },
    )
    .await;
    let questions = left.questions();
    assert_eq!(questions.len(), 2);
    assert!(left.folder.join("notes.txt").is_file());
    assert_eq!(left.said(), format!("Session deleted: `{}`.", left.id));
    // The failed question's entry is settled, not left pending.
    let client = left.harness.client.lock().unwrap();
    let settled = client.updates.iter().rev().find_map(|update| match update {
        SessionUpdate::ToolCallUpdate(update)
            if update.tool_call_id == questions[1].tool_call.tool_call_id =>
        {
            update.fields.status
        }
        _ => None,
    });
    assert_eq!(serde_json::to_value(settled).unwrap(), json!("failed"));
}

/// When git cannot say what is changed, the refusal reaches the editor as a
/// command failure after the session's words, and the worktree stays.
#[tokio::test]
async fn a_worktree_git_cannot_read_says_why_it_stays() {
    let left = deleted_in_worktree(
        "delete",
        Worktree {
            broken: true,
            ..Worktree::default()
        },
    )
    .await;
    assert!(left.folder.is_dir());
    let said = left.said();
    let first = format!("Session deleted: `{}`.\n\n", left.id);
    let failure = said.strip_prefix(first.as_str()).unwrap_or(&said);
    assert!(
        failure.starts_with(&format!("{} ", agent::present::glyph::FAILED)),
        "{said}"
    );
    assert!(said.starts_with(&first), "{said}");
}

/// A worktree whose folder is gone has git's record pruned, and nothing fails.
#[tokio::test]
async fn deleting_a_session_whose_worktree_folder_is_gone_prunes_it_quietly() {
    let left = deleted_in_worktree(
        "delete",
        Worktree {
            folder_gone: true,
            ..Worktree::default()
        },
    )
    .await;
    assert_eq!(left.said(), format!("Session deleted: `{}`.", left.id));
    assert_eq!(left.questions().len(), 1);
    assert_eq!(
        git(&left.repo, &["worktree", "list", "--porcelain"])
            .matches("worktree ")
            .count(),
        1,
        "git's record of it is pruned"
    );
}

/// A session that ran outside a worktree is deleted as before.
#[tokio::test]
async fn deleting_a_session_outside_a_worktree_says_only_that_it_is_deleted() {
    let ((id, said, asked), _harness) = run("delete", Some("openai:alpha"), async |cx, harness| {
        let id = saved_in(harness, &harness.dir.0.join("plain")).await?;
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, &format!("/resume delete {id}")).await?;
        let client = harness.client.lock().unwrap();
        Ok((
            id,
            all_agent_text(&client),
            client.permission_requests.len(),
        ))
    })
    .await;
    assert_eq!(said, format!("Session deleted: `{id}`."));
    assert_eq!(asked, 1);
}

/// A folder whose sessions are all older than the newest 200 of other
/// folders still lists them: the listing grows until it finds them.
#[tokio::test]
async fn the_editors_session_list_reaches_past_other_folders_newer_sessions() {
    let ((old, listed), _harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let folder = harness.dir.0.clone();
        let old = saved_in(harness, &folder).await?;
        tokio::time::sleep(Duration::from_millis(20)).await;
        let busy = folder.join("busy");
        for _ in 0..210 {
            saved_in(harness, &busy).await?;
        }
        cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
            .block_task()
            .await?;
        let listed = cx
            .send_request(ListSessionsRequest::new().cwd(folder))
            .block_task()
            .await?;
        Ok((old, listed))
    })
    .await;
    let ids: Vec<&str> = listed
        .sessions
        .iter()
        .map(|info| info.session_id.0.as_ref())
        .collect();
    assert_eq!(ids, [old.as_str()]);
}

#[tokio::test]
async fn an_unknown_session_reopens_empty_under_its_id() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
            .block_task()
            .await?;
        cx.send_request(LoadSessionRequest::new("lulu-1", harness.dir.0.clone()))
            .block_task()
            .await?;
        cx.send_request(PromptRequest::new(
            "lulu-1",
            vec![ContentBlock::Text(TextContent::new("hello".to_string()))],
        ))
        .block_task()
        .await?;
        Ok(())
    })
    .await;
    let seen = harness.seen.lock().unwrap();
    assert!(seen.loaded.is_empty(), "nothing is saved to load");
    assert!(
        !harness
            .client
            .lock()
            .unwrap()
            .updates
            .iter()
            .any(|update| matches!(
                update,
                SessionUpdate::AgentMessageChunk(chunk)
                    if matches!(&chunk.content, ContentBlock::Text(text)
                        if text.text == agent::present::UNRECORDED)
            )),
        "a session reopened empty has no turns to say anything about"
    );
    assert_eq!(
        seen.resets,
        ["lulu-1"],
        "the reopened thread starts a fresh session, and only it does"
    );
    assert_eq!(seen.global_resets, 0);
    assert_eq!(seen.chat_sessions, ["lulu-1"], "its turns run under its id");
}

/// `/retry` is advertised, and runs the thread's last question again as a
/// turn the editor sees like any other: never a slash command's text.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn retry_runs_the_threads_last_question_as_a_turn() {
    let (stop, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        let response = cx
            .send_request(PromptRequest::new(
                sid,
                vec![ContentBlock::Text(TextContent::new("/retry".to_string()))],
            ))
            .block_task()
            .await?;
        Ok(response.stop_reason)
    })
    .await;
    assert_eq!(stop, StopReason::EndTurn);
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.retries, [RESERVED_ID]);
    assert!(seen.chats.is_empty(), "{:?}", seen.chats);
    assert!(seen.slashes.is_empty(), "{:?}", seen.slashes);
    let client = harness.client.lock().unwrap();
    let messages: Vec<String> = client
        .updates
        .iter()
        .filter_map(|u| match u {
            SessionUpdate::AgentMessageChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) => Some(text.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(messages, ["Answered on the retry."]);
    let advertised = client.updates.iter().any(|u| match u {
        SessionUpdate::AvailableCommandsUpdate(update) => update
            .available_commands
            .iter()
            .any(|command| command.name == "retry"),
        _ => false,
    });
    assert!(advertised, "the editor's `/` menu offers /retry");
}

/// `/expand` belongs to the terminal UI (`CommandScope::Tui`): the editor's
/// `/` menu never offers it, though the agent lists it, and a prompt naming
/// it is not run as a command but goes to the model like any text.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_terminal_only_command_is_never_advertised() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        cx.send_request(PromptRequest::new(
            sid,
            vec![ContentBlock::Text(TextContent::new("/expand".to_string()))],
        ))
        .block_task()
        .await?;
        Ok(())
    })
    .await;
    let seen = harness.seen.lock().unwrap();
    assert!(!seen.command_sessions.is_empty(), "the agent listed it");
    assert!(seen.slashes.is_empty(), "{:?}", seen.slashes);
    assert_eq!(seen.chats, ["/expand"]);
    let client = harness.client.lock().unwrap();
    let menus: Vec<Vec<String>> = client
        .updates
        .iter()
        .filter_map(|u| match u {
            SessionUpdate::AvailableCommandsUpdate(update) => Some(
                update
                    .available_commands
                    .iter()
                    .map(|command| command.name.clone())
                    .collect(),
            ),
            _ => None,
        })
        .collect();
    assert!(!menus.is_empty(), "the editor got its `/` menu");
    for menu in &menus {
        assert!(menu.contains(&"clear".to_string()), "{menu:?}");
        assert!(!menu.contains(&"expand".to_string()), "{menu:?}");
    }
}

#[tokio::test]
async fn clear_keeps_the_threads_session_id() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        cx.send_request(PromptRequest::new(
            sid.clone(),
            vec![ContentBlock::Text(TextContent::new("/clear".to_string()))],
        ))
        .block_task()
        .await?;
        cx.send_request(PromptRequest::new(
            sid,
            vec![ContentBlock::Text(TextContent::new("hello".to_string()))],
        ))
        .block_task()
        .await?;
        Ok(())
    })
    .await;
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.slashes, ["clear"]);
    assert_eq!(seen.slash_sessions, [RESERVED_ID]);
    assert_eq!(
        seen.chat_sessions,
        [RESERVED_ID],
        "the turn after /clear still names the thread's id"
    );
}

#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn deleting_the_threads_conversation_moves_the_thread_to_a_new_one() {
    let ((), harness) = run("delete", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        harness
            .store
            .save_transcript(
                RESERVED_ID,
                &[Message::user("forget me")],
                "openai:alpha",
                &harness.dir.0.to_string_lossy(),
            )
            .await
            .map_err(|e| util::internal_error(e.to_string()))?;
        cx.send_request(PromptRequest::new(
            sid.clone(),
            vec![ContentBlock::Text(TextContent::new(format!(
                "/session delete {RESERVED_ID}"
            )))],
        ))
        .block_task()
        .await?;
        cx.send_request(PromptRequest::new(
            sid,
            vec![ContentBlock::Text(TextContent::new("hello".to_string()))],
        ))
        .block_task()
        .await?;
        Ok(())
    })
    .await;
    assert!(
        harness.store.load_transcript(RESERVED_ID).await.is_err(),
        "the deleted conversation stays deleted"
    );
    let seen = harness.seen.lock().unwrap();
    assert_eq!(
        seen.resets,
        [RESERVED_ID],
        "the delete runs the deleted conversation's session boundary"
    );
    assert_eq!(seen.global_resets, 0, "no other thread is reset");
    assert_eq!(
        seen.chat_sessions,
        [NEXT_RESERVED_ID],
        "the next turn saves under a fresh id, not the deleted one"
    );
}

/// The `mode` option's current value in `options`.
fn mode_value(options: &[SessionConfigOption]) -> serde_json::Value {
    option_value(options, "mode")
}

/// The current value of option `id` in `options`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn option_value(options: &[SessionConfigOption], id: &str) -> serde_json::Value {
    let option = options
        .iter()
        .find(|o| o.id.0.as_ref() == id)
        .unwrap_or_else(|| panic!("{id} option"));
    serde_json::to_value(option).unwrap()["currentValue"].clone()
}

/// An effort chosen on session A is saved as the default, so session B,
/// opened after, starts at it, over the wire. The change applies without
/// waiting for the prompt boundary, names A's own session, and each thread
/// reports its own level through the config options and `/effort`; `/effort`
/// tells the editor, so the effort selector follows.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn effort_on_one_session_is_where_a_new_session_starts() {
    let ((a_options, b_options), harness) =
        run("allow", Some("openai:alpha"), async |cx, harness| {
            let a = initialize_and_open(&cx, &harness.dir.0).await?;
            let a_options = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    a.clone(),
                    "effort",
                    "high",
                ))
                .block_task()
                .await?
                .config_options;
            let b = cx
                .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?
                .session_id;
            for sid in [&b, &a] {
                prompt(&cx, sid, "/effort").await?;
            }
            prompt(&cx, &b, "/effort xhigh").await?;
            let b_options = cx
                .send_request(SetSessionConfigOptionRequest::new(b, "mode", "manual"))
                .block_task()
                .await?
                .config_options;
            Ok((a_options, b_options))
        })
        .await;
    assert_eq!(option_value(&a_options, "effort"), "high");
    assert_eq!(option_value(&b_options, "effort"), "xhigh");
    assert_eq!(
        harness.seen.lock().unwrap().settings,
        [
            format!("{RESERVED_ID}=effort=high"),
            format!("{NEXT_RESERVED_ID}=effort=xhigh"),
            format!("{NEXT_RESERVED_ID}=mode=manual"),
        ]
    );
    let client = harness.client.lock().unwrap();
    let reports: Vec<String> = client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentMessageChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) if text.text.contains("| current |") => {
                    Some(text.text.clone())
                }
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(reports.len(), 2, "{reports:?}");
    assert!(
        reports[0].contains("| current | high |"),
        "B starts at the saved default: {}",
        reports[0]
    );
    assert!(
        reports[1].contains("| current | high |"),
        "A: {}",
        reports[1]
    );
    assert!(client.updates.iter().any(|update| matches!(
        update,
        SessionUpdate::ConfigOptionUpdate(update)
            if option_value(&update.config_options, "effort") == "xhigh"
    )));
}

/// The skill commands in every `available_commands_update` the client got,
/// in order.
fn advertised_skills(client: &ClientSide) -> Vec<String> {
    client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AvailableCommandsUpdate(update) => Some(update),
            _ => None,
        })
        .flat_map(|update| &update.available_commands)
        .filter(|command| command.name.ends_with("-skill"))
        .map(|command| command.name.clone())
        .collect()
}

/// A profile chosen on session A is saved as the default, so session B,
/// opened after, starts with it. The change names A's own session and applies
/// without waiting for the prompt boundary; each thread reports its own
/// profile and lists its own profile's skills, and `/profile` takes an alias
/// and tells the editor, so the selector follows.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_profile_on_one_session_is_where_a_new_session_starts() {
    let ((a_options, b_options), harness) = run("allow", None, async |cx, harness| {
        let a = initialize_and_open(&cx, &harness.dir.0).await?;
        let a_options = cx
            .send_request(SetSessionConfigOptionRequest::new(a, "profile", "claude"))
            .block_task()
            .await?
            .config_options;
        let b = cx
            .send_request(NewSessionRequest::new(harness.dir.0.clone()))
            .block_task()
            .await?
            .session_id;
        let b_options = cx
            .send_request(SetSessionConfigOptionRequest::new(
                b.clone(),
                "mode",
                "manual",
            ))
            .block_task()
            .await?
            .config_options;
        prompt(&cx, &b, "/profile Codex").await?;
        Ok((a_options, b_options))
    })
    .await;
    assert_eq!(option_value(&a_options, "profile"), "claude");
    assert_eq!(option_value(&b_options, "profile"), "claude");
    let seen = harness.seen.lock().unwrap();
    assert_eq!(
        seen.settings,
        [
            format!("{RESERVED_ID}=profile=claude"),
            format!("{NEXT_RESERVED_ID}=mode=manual"),
            format!("{NEXT_RESERVED_ID}=profile=agents"),
        ]
    );
    assert!(
        seen.command_sessions.iter().any(|id| id == RESERVED_ID),
        "A's commands are A's: {:?}",
        seen.command_sessions
    );
    let client = harness.client.lock().unwrap();
    let skills = advertised_skills(&client);
    assert!(skills.contains(&"claude-skill".to_string()), "{skills:?}");
    assert_eq!(skills.last().map(String::as_str), Some("agents-skill"));
    assert!(client.updates.iter().any(|update| matches!(
        update,
        SessionUpdate::ConfigOptionUpdate(update)
            if option_value(&update.config_options, "profile") == "agents"
    )));
    drop(client);
    assert_eq!(seen.config_reloads, 0, "nothing is rebuilt or rewritten");
}

#[tokio::test]
async fn config_options_change_the_agent_and_answer_with_the_refreshed_set() {
    let (options, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        let response = cx
            .send_request(SetSessionConfigOptionRequest::new(sid, "mode", "bypass"))
            .block_task()
            .await?;
        Ok(response.config_options)
    })
    .await;
    assert_eq!(mode_value(&options), "bypass");
    assert_eq!(
        harness.seen.lock().unwrap().settings,
        [format!("{RESERVED_ID}=mode=bypass")],
        "the change names the thread's own session"
    );
}

/// `bypass` on session A is saved as the default, so session B, opened
/// after, starts in it, over the wire. Each thread reports its own mode,
/// through the config options and `/permissions`, and only A's session's
/// change reached the agent as a session setting.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn bypass_on_one_session_is_where_a_new_session_starts() {
    let ((a_options, b_options), harness) =
        run("allow", Some("openai:alpha"), async |cx, harness| {
            let a = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(SetSessionModeRequest::new(a.clone(), "bypass"))
                .block_task()
                .await?;
            // B opens after A chose its mode: opening it must not reset A.
            let b = cx
                .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?
                .session_id;
            for sid in [&b, &a] {
                cx.send_request(PromptRequest::new(
                    sid.clone(),
                    vec![ContentBlock::Text(TextContent::new(
                        "/permissions".to_string(),
                    ))],
                ))
                .block_task()
                .await?;
            }
            // A no-op change on each reports each thread's options.
            let a_options = cx
                .send_request(SetSessionConfigOptionRequest::new(a, "mode", "bypass"))
                .block_task()
                .await?
                .config_options;
            let b_options = cx
                .send_request(SetSessionConfigOptionRequest::new(b, "mode", "manual"))
                .block_task()
                .await?
                .config_options;
            Ok((a_options, b_options))
        })
        .await;
    assert_eq!(mode_value(&a_options), "bypass");
    assert_eq!(mode_value(&b_options), "manual");
    assert_eq!(
        harness.seen.lock().unwrap().settings,
        [
            format!("{RESERVED_ID}=mode=bypass"),
            format!("{RESERVED_ID}=mode=bypass"),
            format!("{NEXT_RESERVED_ID}=mode=manual"),
        ]
    );
    let client = harness.client.lock().unwrap();
    let reports: Vec<String> = client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentMessageChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) if text.text.contains("| mode |") => {
                    Some(text.text.clone())
                }
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(reports.len(), 2, "{reports:?}");
    assert!(
        reports[0].contains("| mode | bypass |"),
        "B starts in the saved default: {}",
        reports[0]
    );
    assert!(
        reports[1].contains("| mode | bypass |"),
        "A: {}",
        reports[1]
    );
}

/// `/permissions <mode>` changes the thread's session and tells the editor,
/// so its mode picker follows.
#[tokio::test]
async fn the_permissions_command_announces_the_new_mode() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        cx.send_request(PromptRequest::new(
            sid,
            vec![ContentBlock::Text(TextContent::new(
                "/permissions auto".to_string(),
            ))],
        ))
        .block_task()
        .await?;
        Ok(())
    })
    .await;
    assert_eq!(
        harness.seen.lock().unwrap().settings,
        [format!("{RESERVED_ID}=mode=auto")]
    );
    let client = harness.client.lock().unwrap();
    assert!(client.updates.iter().any(|update| matches!(
        update,
        SessionUpdate::CurrentModeUpdate(update) if update.current_mode_id.0.as_ref() == "auto"
    )));
    assert!(client.updates.iter().any(|update| matches!(
        update,
        SessionUpdate::ConfigOptionUpdate(update) if mode_value(&update.config_options) == "auto"
    )));
}

/// Send `text` as a prompt in thread `sid` and wait for its answer.
async fn prompt(cx: &ConnectionTo<Agent>, sid: &SessionId, text: &str) -> Result<()> {
    cx.send_request(PromptRequest::new(
        sid.clone(),
        vec![ContentBlock::Text(TextContent::new(text.to_string()))],
    ))
    .block_task()
    .await?;
    Ok(())
}

/// Save a one-message transcript in `harness`'s store; returns its id.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn saved_session(harness: &Harness) -> Result<String> {
    let cwd = harness.dir.0.clone();
    let id = harness
        .store
        .reserve_session_id(&cwd)
        .await
        .map_err(|e| util::internal_error(e.to_string()))?;
    harness
        .store
        .save_transcript(
            &id,
            &[Message::user("earlier")],
            "openai:alpha",
            &cwd.to_string_lossy(),
        )
        .await
        .map_err(|e| util::internal_error(e.to_string()))?;
    Ok(id)
}

/// The `current_mode_update`s the editor received, in order.
fn announced_modes(client: &ClientSide) -> Vec<String> {
    client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::CurrentModeUpdate(update) => Some(update.current_mode_id.0.to_string()),
            _ => None,
        })
        .collect()
}

/// Opening, loading or reopening another thread leaves a thread's own mode
/// alone, in what ACP reports and in what the agent enforces. Thread B's
/// choice (`bypass`), saved as the configured default, is looser than thread
/// A's (`manual`), so a reset of A would silently let its writes through.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn opening_or_loading_another_thread_keeps_a_threads_stricter_mode() {
    let (saved, harness) = run_in(
        "bypass",
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let cwd = harness.dir.0.clone();
            let a = initialize_and_open(&cx, &cwd).await?;
            cx.send_request(SetSessionModeRequest::new(a.clone(), "manual"))
                .block_task()
                .await?;
            let b = cx
                .send_request(NewSessionRequest::new(cwd.clone()))
                .block_task()
                .await?
                .session_id;
            cx.send_request(SetSessionModeRequest::new(b.clone(), "bypass"))
                .block_task()
                .await?;
            let saved = saved_session(harness).await?;
            cx.send_request(LoadSessionRequest::new(saved.clone(), cwd.clone()))
                .block_task()
                .await?;
            cx.send_request(LoadSessionRequest::new("lulu-9", cwd))
                .block_task()
                .await?;
            for sid in [&a, &b] {
                prompt(&cx, sid, "run it").await?;
            }
            prompt(&cx, &a, "/permissions").await?;
            Ok(saved)
        },
    )
    .await;
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.global_resets, 0, "no boundary reaches every thread");
    assert_eq!(seen.loaded, [saved]);
    assert_eq!(seen.resets, ["lulu-9"]);
    assert_eq!(seen.chat_sessions, [RESERVED_ID, NEXT_RESERVED_ID]);
    assert_eq!(seen.approvals, [ApprovalAnswer::AllowOnce], "only A asked");
    let client = harness.client.lock().unwrap();
    let asked: Vec<&str> = client
        .permission_requests
        .iter()
        .map(|request| request.session_id.0.as_ref())
        .collect();
    assert_eq!(asked, [RESERVED_ID], "A asks; B runs in its bypass");
    assert!(
        client.updates.iter().any(|update| matches!(
            update,
            SessionUpdate::AgentMessageChunk(chunk)
                if matches!(&chunk.content, ContentBlock::Text(text) if text.text.contains("| mode | manual |"))
        )),
        "A still reports its own mode"
    );
    assert!(
        announced_modes(&client).is_empty(),
        "nothing told A's picker another mode"
    );
}

/// Loading a saved session into a thread, or clearing it, returns that
/// thread to the configured default, in the agent and in the editor's mode
/// picker. A thread's own choice is saved as the default too, so thread B's
/// `manual`, chosen after A's `bypass`, is the default A returns to. B is
/// opened first: the thread opened last is the one `/session load` moves.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn loading_or_clearing_a_threads_session_announces_the_default() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let b = initialize_and_open(&cx, &harness.dir.0).await?;
        let a = cx
            .send_request(NewSessionRequest::new(harness.dir.0.clone()))
            .block_task()
            .await?
            .session_id;
        let saved = saved_session(harness).await?;
        cx.send_request(SetSessionModeRequest::new(a.clone(), "bypass"))
            .block_task()
            .await?;
        cx.send_request(SetSessionModeRequest::new(b.clone(), "manual"))
            .block_task()
            .await?;
        prompt(&cx, &a, &format!("/session load {saved}")).await?;
        prompt(&cx, &a, "run it").await?;
        cx.send_request(SetSessionModeRequest::new(a.clone(), "bypass"))
            .block_task()
            .await?;
        cx.send_request(SetSessionModeRequest::new(b, "manual"))
            .block_task()
            .await?;
        prompt(&cx, &a, "/clear").await?;
        prompt(&cx, &a, "run it").await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    assert_eq!(
        announced_modes(&client),
        ["manual", "manual"],
        "the load and the clear each tell the picker"
    );
    assert_eq!(
        client.permission_requests.len(),
        2,
        "both turns ran at the default and asked"
    );
    assert_eq!(
        harness.seen.lock().unwrap().approvals,
        [ApprovalAnswer::AllowOnce, ApprovalAnswer::AllowOnce]
    );
}

/// `/session load` moves the thread to another conversation: the agent resets
/// the one it opens, and the thread ends the one it leaves, so that
/// conversation's state does not outlive it (#510).
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn loading_a_session_ends_the_conversation_the_thread_left() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let a = initialize_and_open(&cx, &harness.dir.0).await?;
        let saved = saved_session(harness).await?;
        prompt(&cx, &a, &format!("/session load {saved}")).await?;
        Ok(())
    })
    .await;
    let seen = harness.seen.lock().unwrap();
    assert_eq!(
        seen.resets,
        [RESERVED_ID],
        "the conversation the thread opened with is ended"
    );
    assert_eq!(seen.global_resets, 0, "no other thread is reset");
}

/// `/resume load` says what a session keeps, in the words every frontend
/// uses: your messages and its answers, not the steps.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn loading_a_session_says_it_shows_the_words_only() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let a = initialize_and_open(&cx, &harness.dir.0).await?;
        let saved = saved_session(harness).await?;
        prompt(&cx, &a, &format!("/session load {saved}")).await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    assert!(
        client.updates.iter().any(|update| matches!(
            update,
            SessionUpdate::AgentMessageChunk(chunk)
                if matches!(&chunk.content, ContentBlock::Text(text)
                    if text.text.contains(agent::present::SAVED_KEEPS))
        )),
        "{:?}",
        client.updates
    );
}

/// The updates that ended each call, by call id, in order.
fn call_ends(client: &ClientSide) -> Vec<(String, ToolCallUpdateFields)> {
    client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::ToolCallUpdate(update) => {
                Some((update.tool_call_id.0.to_string(), update.fields.clone()))
            }
            _ => None,
        })
        .collect()
}

/// A content's text, or its diff as `(path, old, new)`.
#[derive(Debug, PartialEq)]
enum Shown {
    Text(String),
    Diff(PathBuf, Option<String>, String),
}

fn shown(fields: &ToolCallUpdateFields) -> Vec<Shown> {
    fields
        .content
        .iter()
        .flatten()
        .filter_map(|content| match content {
            ToolCallContent::Content(content) => match &content.content {
                ContentBlock::Text(text) => Some(Shown::Text(text.text.clone())),
                _ => None,
            },
            ToolCallContent::Diff(diff) => Some(Shown::Diff(
                diff.path.clone(),
                diff.old_text.clone(),
                diff.new_text.clone(),
            )),
            _ => None,
        })
        .collect()
}

/// A step ends as the TUI's row does (§9.6, §9.7): a read titled with its
/// size and time, an edit carrying its diff (path made absolute against the
/// thread's folder), a failed run its last 3 lines of output.
#[tokio::test]
async fn a_step_ends_with_its_meta_its_diff_or_its_failure() {
    let (cwd, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        cx.send_request(PromptRequest::new(
            sid,
            vec![ContentBlock::Text(TextContent::new(STEPS_PROMPT))],
        ))
        .block_task()
        .await?;
        Ok(harness.dir.0.clone())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let ends = call_ends(&client);
    assert_eq!(
        ends.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
        ["step_0", "step_1", "step_2"]
    );
    let read = &ends[0].1;
    let title = read.title.as_deref().unwrap();
    let time = title
        .strip_prefix("Read a.rs · 3 lines · ")
        .unwrap_or_else(|| panic!("the size, then the time: {title}"));
    // `12ms`, `1.2s` or `14s`: a number, then its unit.
    let number = time
        .strip_suffix("ms")
        .or_else(|| time.strip_suffix('s'))
        .unwrap_or_else(|| panic!("a time closes the meta: {title}"));
    assert!(number.parse::<f64>().is_ok(), "{title}");
    assert_eq!(shown(read), [Shown::Text("FILE a.rs".to_string())]);

    let edit = &ends[1].1;
    assert!(edit.title.as_deref().unwrap().starts_with("Edit a.rs · "));
    assert_eq!(
        shown(edit),
        [Shown::Diff(
            cwd.join("a.rs"),
            Some("let a = 1;\n".to_string()),
            "let a = 2;\n".to_string()
        )]
    );

    let run = &ends[2].1;
    assert!(
        run.title
            .as_deref()
            .unwrap()
            .starts_with("Run cargo test · exit 101 · "),
        "{:?}",
        run.title
    );
    assert_eq!(serde_json::to_value(run.status).unwrap(), json!("failed"));
    assert_eq!(shown(run), [Shown::Text("two\nthree\nfour".to_string())]);
}

/// A call the run held back (a guard refused to run it) is not a failed tool
/// in the editor: ACP has no such status, so it ends `completed`, its title
/// says `held by lulu`, and what it shows is lulu's notice for the user, not
/// the guard's text for the model.
#[tokio::test]
async fn a_held_call_ends_completed_with_lulus_notice() {
    let (_cwd, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        cx.send_request(PromptRequest::new(
            sid,
            vec![ContentBlock::Text(TextContent::new(HELD_CALL_PROMPT))],
        ))
        .block_task()
        .await?;
        Ok(harness.dir.0.clone())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let ends = call_ends(&client);
    assert_eq!(ends.len(), 1, "{ends:?}");
    let held = &ends[0].1;
    assert_eq!(
        serde_json::to_value(held.status).unwrap(),
        json!("completed")
    );
    assert_eq!(held.title.as_deref(), Some("Read a.rs · held by lulu"));
    assert_eq!(
        shown(held),
        [Shown::Text(agent::Held::Repeated.notice().to_string())]
    );
    // Nothing ran, so there is no raw output to hand an editor.
    assert!(held.raw_output.is_none(), "{:?}", held.raw_output);
}

/// A held call whose end reaches ACP with no start before it is the same: no
/// failure, lulu's notice, and the guard's text is not handed over as raw
/// output.
#[tokio::test]
async fn a_held_end_with_no_start_has_no_raw_output() {
    let (_cwd, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        cx.send_request(PromptRequest::new(
            sid,
            vec![ContentBlock::Text(TextContent::new(HELD_END_ONLY_PROMPT))],
        ))
        .block_task()
        .await?;
        Ok(harness.dir.0.clone())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let ends = call_ends(&client);
    assert_eq!(ends.len(), 1, "{ends:?}");
    let held = &ends[0].1;
    assert_eq!(
        serde_json::to_value(held.status).unwrap(),
        json!("completed")
    );
    assert_eq!(
        shown(held),
        [Shown::Text(agent::Held::Repeated.notice().to_string())]
    );
    assert!(held.raw_output.is_none(), "{:?}", held.raw_output);
}

/// A `bash` step whose output was clamped (`truncated`) ends as a whole one
/// does: completed, titled with its exit, its text the result's summary. The
/// code is one meaning for every tool; ACP must not read it as a failure.
#[tokio::test]
async fn a_clamped_bash_step_ends_as_a_whole_one_does() {
    let (_cwd, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        cx.send_request(PromptRequest::new(
            sid,
            vec![ContentBlock::Text(TextContent::new(CLAMPED_RUN_PROMPT))],
        ))
        .block_task()
        .await?;
        Ok(harness.dir.0.clone())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let ends = call_ends(&client);
    assert_eq!(ends.len(), 1, "{ends:?}");
    let run = &ends[0].1;
    assert_eq!(
        serde_json::to_value(run.status).unwrap(),
        json!("completed")
    );
    assert!(
        run.title
            .as_deref()
            .unwrap()
            .starts_with("Run cargo build · "),
        "{:?}",
        run.title
    );
    assert_eq!(
        shown(run),
        [Shown::Text("exit=0: Compiling lulu".to_string())]
    );
}

/// A replayed step ends as a live one does, with its size and no time: a
/// read titled `Read a.rs · 3 lines`, an edit with the same diff.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_replayed_step_ends_as_a_live_one() {
    let (cwd, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let cwd = harness.dir.0.clone();
        let mut calls = Vec::new();
        let mut results = Vec::new();
        for (at, (tool, args, result)) in scripted_steps().into_iter().take(2).enumerate() {
            calls.push(Part::ToolCall {
                id: format!("call_{at}"),
                name: tool.to_string(),
                args,
            });
            results.push(Part::ToolResult {
                call_id: format!("call_{at}"),
                content: result.to_string().into(),
            });
        }
        let messages = vec![
            Message::user("change a"),
            Message::new(Role::Assistant, calls),
            Message::new(Role::User, results),
            Message::new(
                Role::Assistant,
                vec![Part::Text {
                    content: "Done.".into(),
                }],
            ),
        ];
        let id = harness
            .store
            .reserve_session_id(&cwd)
            .await
            .map_err(|e| util::internal_error(e.to_string()))?;
        harness
            .store
            .save_transcript(&id, &messages, "openai:alpha", &cwd.to_string_lossy())
            .await
            .map_err(|e| util::internal_error(e.to_string()))?;
        cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
            .block_task()
            .await?;
        cx.send_request(LoadSessionRequest::new(id, cwd.clone()))
            .block_task()
            .await?;
        Ok(cwd)
    })
    .await;
    let client = harness.client.lock().unwrap();
    let ends = call_ends(&client);
    assert_eq!(ends.len(), 2, "{ends:?}");
    assert_eq!(ends[0].1.title.as_deref(), Some("Read a.rs · 3 lines"));
    assert_eq!(ends[1].1.title.as_deref(), Some("Edit a.rs"));
    assert_eq!(
        shown(&ends[1].1),
        [Shown::Diff(
            cwd.join("a.rs"),
            Some("let a = 1;\n".to_string()),
            "let a = 2;\n".to_string()
        )]
    );
}

/// The agent messages the editor received, in order.
fn agent_messages(client: &ClientSide) -> Vec<String> {
    client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentMessageChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) => Some(text.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// A compaction inside a turn reaches the editor as the TUI's notice
/// (§9.9), after the answer; a `/compact` between turns says it in its own
/// reply, and its event never opens the next prompt.
#[tokio::test]
async fn a_compaction_in_the_turn_reaches_the_editor_as_its_notice() {
    let (stop, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        cx.send_request(PromptRequest::new(
            sid.clone(),
            vec![ContentBlock::Text(TextContent::new("/compact"))],
        ))
        .block_task()
        .await?;
        let response = cx
            .send_request(PromptRequest::new(
                sid,
                vec![ContentBlock::Text(TextContent::new(COMPACTING_PROMPT))],
            ))
            .block_task()
            .await?;
        Ok(response.stop_reason)
    })
    .await;
    assert_eq!(stop, StopReason::EndTurn);
    assert_eq!(harness.seen.lock().unwrap().slashes, ["compact"]);
    let client = harness.client.lock().unwrap();
    assert_eq!(
        agent_messages(&client),
        ["compact done", "Answered.", "→ Compacted 42 messages → 6"]
    );
}

/// A compaction inside the turn, before its answer, reaches the editor as
/// the same notice as one after it; a `/compact` before the turn still does
/// not (its reply said it).
#[tokio::test]
async fn a_compaction_inside_the_turn_reaches_the_editor_as_its_notice() {
    let (stop, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        let response = cx
            .send_request(PromptRequest::new(
                sid,
                vec![ContentBlock::Text(TextContent::new(
                    COMPACTING_IN_TURN_PROMPT,
                ))],
            ))
            .block_task()
            .await?;
        Ok(response.stop_reason)
    })
    .await;
    assert_eq!(stop, StopReason::EndTurn);
    let client = harness.client.lock().unwrap();
    assert_eq!(
        agent_messages(&client),
        ["→ Compacted 30 messages → 2", "Answered."]
    );
    // The notice while it runs is a thought, and the result follows it.
    let at = |wanted: &dyn Fn(&SessionUpdate) -> bool| client.updates.iter().position(wanted);
    let compacting = at(&|update| {
        matches!(update, SessionUpdate::AgentThoughtChunk(chunk)
            if matches!(&chunk.content, ContentBlock::Text(text)
                if text.text == agent::present::notice(agent::present::COMPACTING)))
    })
    .expect("the notice, as a thought");
    let compacted = at(&|update| {
        matches!(update, SessionUpdate::AgentMessageChunk(chunk)
            if matches!(&chunk.content, ContentBlock::Text(text)
                if text.text.contains("Compacted 30 messages")))
    })
    .expect("the result");
    assert!(compacting < compacted, "the notice first");
}

/// The agent gone mid-prompt is the TUI's `✗ The agent stopped
/// unexpectedly` (§9.10) with ACP's own cause, not a protocol error.
#[tokio::test]
async fn a_gone_agent_reads_as_its_problem() {
    let (stop, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        let response = cx
            .send_request(PromptRequest::new(
                sid,
                vec![ContentBlock::Text(TextContent::new(DYING_PROMPT))],
            ))
            .block_task()
            .await?;
        Ok(response.stop_reason)
    })
    .await;
    assert_eq!(stop, StopReason::EndTurn);
    let client = harness.client.lock().unwrap();
    assert_eq!(
        agent_messages(&client),
        ["✗ The agent stopped unexpectedly\nRestart the agent from your editor."]
    );
}

/// The agent gone with answer text held back (a draft its gate has not
/// judged) sends none of it, nor the thought behind it: only the problem.
/// The calls it stopped are settled; nothing else the turn held is said.
#[tokio::test]
async fn a_gone_agent_sends_nothing_it_held_back() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        let _ = cx
            .send_request(PromptRequest::new(
                sid,
                vec![ContentBlock::Text(TextContent::new(
                    DYING_WITH_HELD_TEXT_PROMPT,
                ))],
            ))
            .block_task()
            .await;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    assert_eq!(
        agent_messages(&client),
        ["✗ The agent stopped unexpectedly\nRestart the agent from your editor."]
    );
    assert!(
        thought_texts(&client.updates).is_empty(),
        "{:?}",
        thought_texts(&client.updates)
    );
}

/// A turn that goes idle before `Done` with a call still running settles the
/// call as stopped: it never reads as completed with an empty result.
#[tokio::test]
async fn an_idle_turn_settles_the_call_still_running_as_stopped() {
    let harness = prompted(IDLE_WITH_CALL_PROMPT, "allow").await;
    let client = harness.client.lock().unwrap();
    assert_eq!(
        call_statuses(&client.updates, "call_idle"),
        [json!("in_progress"), json!("failed")]
    );
    let stopped = client.updates.iter().any(|update| {
        matches!(update, SessionUpdate::ToolCallUpdate(update)
            if update.tool_call_id.0.as_ref() == "call_idle"
                && serde_json::to_string(&update.fields)
                    .is_ok_and(|fields| fields.contains(agent::present::STEP_STOPPED)))
    });
    assert!(stopped, "the stop says why: {:?}", client.updates);
}

/// The same when the idle turn ends a permission wait: the call the request
/// announced settles as stopped, not as a call that completed.
#[tokio::test]
async fn an_idle_turn_ending_a_permission_wait_settles_the_asked_call() {
    let harness = prompted(IDLE_WHILE_ASKING_PROMPT, "allow_late").await;
    let client = harness.client.lock().unwrap();
    assert_eq!(
        call_statuses(&client.updates, "call_ask"),
        [json!("pending"), json!("failed")]
    );
    let stopped = client.updates.iter().any(|update| {
        matches!(update, SessionUpdate::ToolCallUpdate(update)
            if update.tool_call_id.0.as_ref() == "call_ask"
                && serde_json::to_string(&update.fields)
                    .is_ok_and(|fields| fields.contains(agent::present::STEP_STOPPED)))
    });
    assert!(stopped, "the stop says why: {:?}", client.updates);
}

/// What ACP advertises is the builtin table less its terminal-only rows,
/// then the agent's commands (§10): every name and alias of each, once.
#[tokio::test]
async fn the_advertised_commands_are_the_table_and_the_agents() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        initialize_and_open(&cx, &harness.dir.0).await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let advertised: Vec<String> = client
        .updates
        .iter()
        .rev()
        .find_map(|update| match update {
            SessionUpdate::AvailableCommandsUpdate(update) => Some(
                update
                    .available_commands
                    .iter()
                    .map(|command| command.name.clone())
                    .collect(),
            ),
            _ => None,
        })
        .expect("the commands are advertised");
    let mut expected: Vec<String> = agent::commands::Builtin::ALL
        .into_iter()
        .filter(|builtin| builtin.scope().in_acp())
        .flat_map(|builtin| {
            std::iter::once(builtin.name().to_string())
                .chain(builtin.aliases().iter().map(ToString::to_string))
        })
        .collect();
    // The scripted agent's own: `clear` and `compact` are the table's
    // already, its skill is new, and its terminal-only `expand` is left out.
    expected.push("agents-skill".to_string());
    expected.sort();
    let mut advertised = advertised;
    advertised.sort();
    assert_eq!(advertised, expected);
}

/// The text of the agent messages a scenario received, joined.
fn all_agent_text(client: &ClientSide) -> String {
    agent_messages(client).join("\n")
}

/// `/settings` ends with the model's engine and limits, a row each, in the
/// words `/model` and `/status` use (`present::model_fact_rows`).
#[tokio::test]
async fn settings_show_the_engine_and_limits_in_the_shared_words() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, "/settings").await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    let mut cfg = Config::default();
    let mut provider = agent::ProviderConfig::default();
    provider
        .models
        .insert("alpha".to_string(), agent::config::ModelSettings::default());
    cfg.providers.insert(ProviderName::openai(), provider);
    let alpha: ModelRef = "openai:alpha".parse().unwrap();
    let rows =
        agent::present::model_fact_rows(&agent::model_facts::ModelFacts::for_model(&alpha, &cfg));
    assert!(
        text.contains("| Engine | OpenAI, the official endpoint |"),
        "{text}"
    );
    // What each part of a request may take sits among the limits.
    for field in ["Reply room", "Thinking allowance", "Tool result cap"] {
        assert!(text.contains(&format!("| {field} |")), "{field} in {text}");
    }
    for row in rows {
        assert!(
            text.contains(&format!("| {} | {} |", row.field, row.value)),
            "{} in {text}",
            row.field
        );
    }
}

/// `/mode auto` switches the session and saves the default, as the TUI's
/// does; the old name `/permissions` still works, and saves too; `--save` is
/// no word of the command any more.
#[tokio::test]
async fn mode_saves_the_default_under_its_old_name_too() {
    let (config_file, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, "/mode auto").await?;
        prompt(&cx, &sid, "/permissions bypass").await?;
        prompt(&cx, &sid, "/mode auto --save").await?;
        Ok(harness.dir.0.join("config.yaml"))
    })
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(
        text.contains("Saved as default: permission mode auto"),
        "{text}"
    );
    assert!(
        text.contains("Saved as default: permission mode bypass"),
        "{text}"
    );
    assert!(
        text.contains("Unknown permission mode 'auto --save'"),
        "{text}"
    );
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.refreshes, 2, "the agent takes each saved config");
    let saved = std::fs::read_to_string(&config_file).expect("the default is saved");
    assert!(
        saved.contains(
            "  permission:\n    enabled: true\n    configurations:\n      mode: bypass\n"
        ),
        "the permission capability's mode: {saved}"
    );
}

/// The bare `/sandbox` says the Security page and the usage (an editor has no
/// Settings sheet), and `/sandbox network off` saves the switch as the default
/// every session's next command runs under, in the SDK's words.
#[cfg(all(unix, not(lulu_no_sandbox)))]
#[tokio::test]
async fn sandbox_says_its_state_and_saves_a_switch() {
    let (config_file, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, "/sandbox").await?;
        prompt(&cx, &sid, "/sandbox network off").await?;
        prompt(&cx, &sid, "/sandbox sideways").await?;
        Ok(harness.dir.0.join("config.yaml"))
    })
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains("## Sandbox"), "{text}");
    assert!(text.contains("In force: on ("), "{text}");
    assert!(
        text.contains("Usage: /sandbox [on | off"),
        "the report is followed by the usage: {text}"
    );
    assert!(
        text.contains("Sandbox network off. Applies from each session's next turn."),
        "{text}"
    );
    assert!(text.contains("Usage: /sandbox"), "{text}");
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.refreshes, 1, "the agent takes the saved config");
    let saved = std::fs::read_to_string(&config_file).expect("the default is saved");
    assert!(saved.contains("sandbox_network: false"), "{saved}");
}

/// With the sandbox off, the switches under it are saved and change nothing:
/// `/sandbox network off` says it applies when Sandbox is on, and the page's
/// table says so after each of the four values; turning the sandbox back on
/// takes the words away and keeps the saved value.
#[cfg(all(unix, not(lulu_no_sandbox)))]
#[tokio::test]
async fn sandbox_off_says_the_other_switches_apply_when_it_is_on() {
    use agent::capabilities_core::{
        sandbox, Capability, CapabilityGroup, CapabilityKind, CapabilitySetting,
    };
    /// The io capability as the page reads it: its name and its settings.
    struct FakeIo;
    impl Capability for FakeIo {
        fn name(&self) -> &'static str {
            sandbox::CAPABILITY
        }
        fn kind(&self) -> CapabilityKind {
            CapabilityKind::Slot("io")
        }
        fn group(&self) -> CapabilityGroup {
            CapabilityGroup::Core
        }
        fn settings(&self) -> &'static [CapabilitySetting] {
            sandbox::SETTINGS
        }
    }
    let registry = agent::Registry::new();
    registry.register(|_| Arc::new(FakeIo));
    let mut cfg = Config::default();
    let mut provider = agent::ProviderConfig {
        effort_levels: Some(openai_levels()),
        ..Default::default()
    };
    provider
        .models
        .insert("alpha".to_string(), agent::config::ModelSettings::default());
    cfg.providers.insert(ProviderName::openai(), provider);
    let (config_file, harness) = run_registered(
        cfg,
        Arc::new(registry),
        "manual",
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &sid, "/sandbox off").await?;
            prompt(&cx, &sid, "/sandbox network off").await?;
            prompt(&cx, &sid, "/security").await?;
            prompt(&cx, &sid, "/sandbox on").await?;
            prompt(&cx, &sid, "/security").await?;
            Ok(harness.dir.0.join("config.yaml"))
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let messages = agent_messages(&client);
    assert!(
        messages
            .iter()
            .any(|message| message == "Sandbox off. Applies from each session's next turn."),
        "{messages:#?}"
    );
    assert!(
        messages
            .iter()
            .any(|message| message == "Sandbox network off. Applies when Sandbox is on."),
        "{messages:#?}"
    );
    let pages: Vec<&String> = messages
        .iter()
        .filter(|message| message.starts_with("# Security"))
        .collect();
    assert_eq!(pages.len(), 2, "{pages:#?}");
    let (off, on) = (pages[0], pages[1]);
    assert!(off.contains("| Sandbox | off |"), "{off}");
    assert!(
        off.contains("| Network | off (applies when Sandbox is on) |"),
        "{off}"
    );
    assert!(
        off.contains("| Hide credentials | on (applies when Sandbox is on) |"),
        "{off}"
    );
    assert!(
        off.contains("| Also writable | none (applies when Sandbox is on) |"),
        "{off}"
    );
    assert_eq!(
        off.matches("(applies when Sandbox is on)").count(),
        4,
        "{off}"
    );
    assert!(on.contains("| Network | off |"), "{on}");
    assert!(!on.contains("applies when Sandbox is on"), "{on}");
    let saved = std::fs::read_to_string(&config_file).expect("the default is saved");
    assert!(saved.contains("sandbox_network: false"), "{saved}");
}

/// `/security` prints the Security page, five headings in the SDK's order,
/// from the thread's own mode, and takes no other argument than `keys`.
#[tokio::test]
async fn security_prints_the_page_and_takes_only_the_keys_argument() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, "/security").await?;
        prompt(&cx, &sid, "/security now").await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    let headings: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("## "))
        .filter(|heading| {
            [
                "Sandbox",
                "Permission mode",
                "Guards",
                "Protected places",
                "Keys",
            ]
            .contains(heading)
        })
        .collect();
    assert_eq!(
        headings,
        [
            "Sandbox",
            "Permission mode",
            "Guards",
            "Protected places",
            "Keys"
        ],
        "{text}"
    );
    assert!(text.contains("| shell | asks before it runs |"), "{text}");
    assert!(text.contains("Usage: /security"), "{text}");
}

/// `/security` is the thread's own mode, not the saved default: A is in
/// `bypass`, B then chose `manual` (which is saved as the default), and each
/// thread's page marks its own mode and says what that mode does with a
/// finding and with lulu's own folders.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn security_shows_the_threads_own_mode_not_the_saved_default() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let a = initialize_and_open(&cx, &harness.dir.0).await?;
        cx.send_request(SetSessionModeRequest::new(a.clone(), "bypass"))
            .block_task()
            .await?;
        let b = cx
            .send_request(NewSessionRequest::new(harness.dir.0.clone()))
            .block_task()
            .await?
            .session_id;
        cx.send_request(SetSessionModeRequest::new(b.clone(), "manual"))
            .block_task()
            .await?;
        prompt(&cx, &a, "/security").await?;
        prompt(&cx, &b, "/security").await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let pages: Vec<String> = agent_messages(&client)
        .into_iter()
        .filter(|message| message.starts_with("# Security"))
        .collect();
    assert_eq!(pages.len(), 2, "{pages:#?}");
    let (a, b) = (&pages[0], &pages[1]);
    assert!(a.contains("| Bypass (in force) |"), "{a}");
    assert!(!a.contains("| Manual (in force) |"), "{a}");
    assert!(
        a.contains("| shell | runs without asking, but denies"),
        "{a}"
    );
    assert!(
        a.contains("In Bypass: a delete is refused, a write runs without asking"),
        "{a}"
    );
    assert!(b.contains("| Manual (in force) |"), "{b}");
    assert!(b.contains("| shell | asks before it runs |"), "{b}");
    assert!(
        b.contains("In Manual: a write or delete asks before it runs"),
        "{b}"
    );
}

/// `/security keys env` saves where keys are kept in the user's own config, says
/// it applies at the next start, and `/security keys keyring` takes it back; a
/// wrong word gets the usage. The Keys table marks the saved choice.
#[tokio::test]
async fn security_keys_saves_the_key_store() {
    let (config_file, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, "/security keys env").await?;
        prompt(&cx, &sid, "/security").await?;
        prompt(&cx, &sid, "/security keys memory").await?;
        Ok(harness.dir.0.join("config.yaml"))
    })
    .await;
    let text = all_agent_text(&harness.client.lock().unwrap());
    assert!(
        text.contains("Provider keys will come from the environment only"),
        "{text}"
    );
    assert!(text.contains("from the next start"), "{text}");
    assert!(text.contains("| Environment (saved) |"), "{text}");
    assert!(
        text.contains("Usage: /security [keys keyring|env]"),
        "{text}"
    );
    let saved = std::fs::read_to_string(&config_file).expect("the setting is saved");
    assert!(saved.contains("key_store: env"), "{saved}");

    let (config_file, _harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, "/security keys env").await?;
        prompt(&cx, &sid, "/security keys keyring").await?;
        Ok(harness.dir.0.join("config.yaml"))
    })
    .await;
    let saved = std::fs::read_to_string(&config_file).expect("the setting is saved");
    assert!(
        !saved.contains("key_store"),
        "the default leaves the file: {saved}"
    );
}

/// A `/security keys env` whose save fails (the file cannot be written over)
/// says so and claims nothing: the answer is a failure, the page still shows the
/// keyring as the saved choice, and the file is as it was.
#[tokio::test]
async fn security_keys_says_when_the_save_fails() {
    let (file, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        let file = harness.dir.0.join("config.yaml");
        // A file that does not parse is never written over.
        std::fs::write(&file, "model: [unclosed\n").expect("break the file");
        prompt(&cx, &sid, "/security keys env").await?;
        prompt(&cx, &sid, "/security").await?;
        Ok(file)
    })
    .await;
    let text = all_agent_text(&harness.client.lock().unwrap());
    assert!(
        text.contains("Could not save where provider keys are kept"),
        "{text}"
    );
    assert!(text.contains("Nothing was changed."), "{text}");
    assert!(
        !text.contains("Provider keys will come from the environment only"),
        "the answer claimed a save that did not happen: {text}"
    );
    assert!(!text.contains("| Environment (saved) |"), "{text}");
    assert!(text.contains("| OS keyring (saved) |"), "{text}");
    assert_eq!(
        std::fs::read_to_string(&file).expect("the file"),
        "model: [unclosed\n"
    );
}

/// `/effort <level>` saves the level for the model's provider, and
/// `/profile <name>` the profile, as the TUI's do; each also says so.
#[tokio::test]
async fn effort_and_profile_save_the_default() {
    let (config_file, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, "/effort high").await?;
        prompt(&cx, &sid, "/profile claude").await?;
        Ok(harness.dir.0.join("config.yaml"))
    })
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(
        text.contains("Saved as default: effort high for openai"),
        "{text}"
    );
    assert!(
        text.contains("Saved as default: profile claude; it reads "),
        "{text}"
    );
    assert_eq!(harness.seen.lock().unwrap().refreshes, 2);
    let saved = std::fs::read_to_string(&config_file).expect("the defaults are saved");
    assert!(saved.contains("profile: claude"), "{saved}");
    // The effort section keeps a level per provider: `openai: high`.
    assert!(saved.contains("      openai: high\n"), "{saved}");
}

/// `/skills off <name>` saves the switch and rebuilds the agent, as the TUI's
/// does, in the skills capability's words; `/skills remove` of a skill in
/// another agent's folder is refused without a question; a skill lulu made
/// is kept when the editor answers Keep; an unknown form says how to write
/// one.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn skills_forms_save_the_switch_and_refuse_another_agents_skill() {
    let (config_file, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let skill = harness.dir.0.join(".agents/skills/theirs");
        std::fs::create_dir_all(&skill).map_err(|e| util::internal_error(e.to_string()))?;
        std::fs::write(
            skill.join("SKILL.md"),
            "---\nname: theirs\ndescription: Theirs\n---\nBody\n",
        )
        .map_err(|e| util::internal_error(e.to_string()))?;
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, "/skills off theirs").await?;
        prompt(&cx, &sid, "/skills remove theirs").await?;
        prompt(&cx, &sid, "/skills new").await?;
        prompt(&cx, &sid, "/skills new mine --project").await?;
        prompt(&cx, &sid, "/skills remove mine").await?;
        Ok(harness.dir.0.join("config.yaml"))
    })
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains("Skill theirs is off"), "{text}");
    assert!(
        text.contains("lulu removes only the skills in its own folders"),
        "{text}"
    );
    assert!(text.contains("Usage: /skills"), "{text}");
    assert!(text.contains("Created skill mine"), "{text}");
    assert!(text.contains("Kept skill mine."), "{text}");
    assert!(harness.dir.0.join(".lulu/skills/mine/SKILL.md").exists());
    assert_eq!(
        harness.seen.lock().unwrap().refreshes,
        2,
        "one rebuild a change, none for a kept skill"
    );
    let saved = std::fs::read_to_string(&config_file).expect("the switch is saved");
    assert!(
        saved.contains("off:") && saved.contains(".agents/skills/theirs"),
        "{saved}"
    );
    assert!(harness
        .dir
        .0
        .join(".agents/skills/theirs/SKILL.md")
        .exists());
}

/// `/skills folder add <path>` saves the folder to the config and rebuilds the
/// agent, in the skills capability's words, and the skills in it are read; a
/// form the capability refuses (a path that leaves the workspace, removing a
/// convention's folder) changes and rebuilds nothing and says why; `folder
/// off` keeps the folder listed and stops reading it.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn skills_folder_forms_save_the_folder_and_refuse_in_words() {
    let (config_file, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let skill = harness.dir.0.join("tools/one");
        std::fs::create_dir_all(&skill).map_err(|e| util::internal_error(e.to_string()))?;
        std::fs::write(
            skill.join("SKILL.md"),
            "---\nname: one\ndescription: One\n---\nBody\n",
        )
        .map_err(|e| util::internal_error(e.to_string()))?;
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, "/skills folder add ./tools/").await?;
        prompt(&cx, &sid, "/skills folder add ../outside").await?;
        prompt(&cx, &sid, "/skills folder remove .agents/skills").await?;
        prompt(&cx, &sid, "/skills folder add").await?;
        prompt(&cx, &sid, "/skills folder off tools").await?;
        Ok(harness.dir.0.join("config.yaml"))
    })
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(
        text.contains(
            "Reading skills from tools in each project: its skills ask before they load."
        ),
        "{text}"
    );
    assert!(text.contains("`..` is not allowed"), "{text}");
    assert!(
        text.contains("turn it off with /skills folder off .agents/skills"),
        "{text}"
    );
    assert!(text.contains("Usage: /skills"), "{text}");
    assert!(
        text.contains("Skills folder tools is off: its skills are not read."),
        "{text}"
    );
    assert_eq!(
        harness.seen.lock().unwrap().refreshes,
        2,
        "one rebuild a change, none for a refusal"
    );
    let saved = std::fs::read_to_string(&config_file).expect("the folder is saved");
    assert!(
        saved.contains("folders:") && saved.contains("path: tools") && saved.contains("on: false"),
        "{saved}"
    );
    assert!(harness.dir.0.join("tools/one/SKILL.md").exists());
}

/// `/skills remove` of a skill lulu made asks the editor, and Remove deletes
/// its folder and rebuilds the agent.
#[tokio::test]
async fn skills_remove_deletes_a_lulu_skill_once_the_editor_answers_remove() {
    let ((), harness) = run("delete", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, "/skills new mine --project").await?;
        prompt(&cx, &sid, "/skills remove mine").await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains("Removed skill mine."), "{text}");
    assert!(!harness.dir.0.join(".lulu/skills/mine").exists());
    assert_eq!(harness.seen.lock().unwrap().refreshes, 2);
    let asked = &client.permission_requests;
    assert_eq!(asked.len(), 1, "one question, for the removal");
}

/// Write a project plugin `name` (a manifest and nothing else) in `workspace`.
fn write_project_plugin(workspace: &Path, name: &str) -> PathBuf {
    let dir = workspace.join(".lulu/plugins").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        format!(
            r#"{{"$schema":"https://agent-plugins.org/schemas/1.0.0/plugin.schema.json","name":"{name}"}}"#
        ),
    )
    .unwrap();
    dir
}

/// `/plugins trust`, `off` and `reload` save the change and rebuild the agent
/// in the plugins capability's words, as the TUI does; a removal the editor
/// answers Keep removes nothing; an unknown name and an unknown form are
/// refused in words.
#[tokio::test]
async fn plugins_forms_save_the_change_and_keep_a_plugin_the_editor_keeps() {
    let (config_file, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let dir = write_project_plugin(&harness.dir.0, "acp-proj");
        assert!(dir.exists());
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, "/plugins trust acp-proj").await?;
        prompt(&cx, &sid, "/plugins off acp-proj").await?;
        prompt(&cx, &sid, "/plugins reload").await?;
        prompt(&cx, &sid, "/plugins remove acp-proj").await?;
        prompt(&cx, &sid, "/plugins remove missing").await?;
        prompt(&cx, &sid, "/plugins on").await?;
        Ok(harness.dir.0.join("config.yaml"))
    })
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains("Trusted plugin acp-proj"), "{text}");
    assert!(text.contains("Plugin acp-proj is off"), "{text}");
    assert!(text.contains("Reloaded skills: "), "{text}");
    assert!(text.contains("Reloaded plugins: "), "{text}");
    assert!(text.contains("Kept plugin acp-proj."), "{text}");
    assert!(text.contains("No plugin named missing"), "{text}");
    assert!(text.contains("Usage: /plugins"), "{text}");
    assert!(harness
        .dir
        .0
        .join(".lulu/plugins/acp-proj/plugin.json")
        .exists());
    assert_eq!(
        harness.seen.lock().unwrap().refreshes,
        3,
        "one rebuild a change and one for the reload, none for a kept plugin"
    );
    let saved = std::fs::read_to_string(&config_file).expect("the change is saved");
    assert!(
        saved.contains("trusted:") && saved.contains("off:"),
        "{saved}"
    );
}

/// `/plugins remove` asks the editor, and Remove deletes the folder and
/// rebuilds the agent.
#[tokio::test]
async fn plugins_remove_deletes_the_folder_once_the_editor_answers_remove() {
    let ((), harness) = run("delete", Some("openai:alpha"), async |cx, harness| {
        write_project_plugin(&harness.dir.0, "acp-gone");
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, "/plugins remove acp-gone").await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains("Removed plugin acp-gone."), "{text}");
    assert!(!harness.dir.0.join(".lulu/plugins/acp-gone").exists());
    assert_eq!(harness.seen.lock().unwrap().refreshes, 1);
    assert_eq!(client.permission_requests.len(), 1, "one question");
}

/// `/title <words>` names the thread's saved conversation, in the SDK's
/// words; before anything is saved it says to send a message first.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn title_names_the_threads_saved_conversation() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, "/title too early").await?;
        harness
            .store
            .save_transcript(
                RESERVED_ID,
                &[Message::user("fix the bridge")],
                "openai:alpha",
                &harness.dir.0.to_string_lossy(),
            )
            .await
            .map_err(|e| util::internal_error(e.to_string()))?;
        prompt(&cx, &sid, "/title  Bridge   rewrite").await?;
        prompt(&cx, &sid, "/title").await?;
        Ok(())
    })
    .await;
    let titled = harness.store.session_meta(RESERVED_ID).await.unwrap();
    assert_eq!(titled.title.as_deref(), Some("Bridge rewrite"));
    let client = harness.client.lock().unwrap();
    let said = agent_messages(&client);
    assert_eq!(
        said,
        [
            format!("✗ {}", agent::present::TITLE_NOTHING_SAVED),
            "Session titled: Bridge rewrite".to_string(),
            format!("✗ {}", agent::present::TITLE_USAGE),
        ]
    );
}

/// `/archive` puts the thread's saved conversation away and continues the
/// thread in a new one: the editor's session id is the same, the archived
/// conversation is kept (the next turn does not write over it), and before
/// anything is saved it says to send a message first.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn archive_puts_the_threads_conversation_away_and_moves_the_thread_on() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, "/archive").await?;
        harness
            .store
            .save_transcript(
                RESERVED_ID,
                &[Message::user("fix the bridge")],
                "openai:alpha",
                &harness.dir.0.to_string_lossy(),
            )
            .await
            .map_err(|e| util::internal_error(e.to_string()))?;
        prompt(&cx, &sid, "/archive").await?;
        prompt(&cx, &sid, "hello").await?;
        Ok(())
    })
    .await;
    let kept = harness.store.session_meta(RESERVED_ID).await.unwrap();
    assert!(kept.archived, "kept, and put away");
    assert_eq!(
        harness
            .store
            .load_transcript(RESERVED_ID)
            .await
            .unwrap()
            .len(),
        1,
        "the next turn did not write over it"
    );
    let client = harness.client.lock().unwrap();
    assert_eq!(
        agent_messages(&client)[..2],
        [
            agent::present::ARCHIVE_NOTHING_SAVED.to_string(),
            format!(
                "Archived fix the bridge. This thread continues in a new session: `{NEXT_RESERVED_ID}`."
            ),
        ]
    );
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.resets, [RESERVED_ID], "its session boundary ran");
    assert_eq!(seen.chat_sessions, [NEXT_RESERVED_ID]);
}

/// `/resume list` leaves archived sessions out and `/resume --archived` lists
/// them alone, marked; loading an archived one restores it and says so.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn resume_list_leaves_archived_out_and_archived_lists_them_alone() {
    let ((kept, away), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let a = initialize_and_open(&cx, &harness.dir.0).await?;
        let kept = saved_session(harness).await?;
        let away = saved_session(harness).await?;
        agent::sessions::archive(harness.store.as_ref(), &away, true, false).await;
        // The agent's load takes an archived session out of the archive and
        // says so (tested in the session layer); the fake answers as it would.
        harness
            .seen
            .lock()
            .unwrap()
            .restores
            .insert(away.clone(), "Restored earlier".to_string());
        prompt(&cx, &a, "/resume list").await?;
        prompt(&cx, &a, "/resume --archived").await?;
        prompt(&cx, &a, &format!("/resume load {away}")).await?;
        Ok((kept, away))
    })
    .await;
    let client = harness.client.lock().unwrap();
    let said = agent_messages(&client);
    assert!(
        said[0].contains(&kept) && !said[0].contains(&away),
        "{}",
        said[0]
    );
    assert!(
        said[1].contains(&away) && !said[1].contains(&kept),
        "{}",
        said[1]
    );
    assert!(said[1].contains("archived"), "marked: {}", said[1]);
    assert!(said[2].contains("Restored earlier"), "{}", said[2]);
}

/// `/resume list` puts the pinned sessions first, in pin order, and marks them
/// `pinned` in a State column; with no pin the table has no State column.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn resume_list_puts_pinned_sessions_first_and_marks_them() {
    let ((oldest, newest), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let a = initialize_and_open(&cx, &harness.dir.0).await?;
        let oldest = saved_session(harness).await?;
        let newest = saved_session(harness).await?;
        prompt(&cx, &a, "/resume list").await?;
        agent::sessions::pin(harness.store.as_ref(), &oldest, true).await;
        prompt(&cx, &a, "/resume list").await?;
        Ok((oldest, newest))
    })
    .await;
    let client = harness.client.lock().unwrap();
    let said = agent_messages(&client);
    assert!(
        !said[0].contains("State") && !said[0].contains("pinned"),
        "{}",
        said[0]
    );
    let (first, second) = (
        said[1].find(&oldest).unwrap(),
        said[1].find(&newest).unwrap(),
    );
    assert!(first < second, "the pinned one first: {}", said[1]);
    assert!(said[1].contains("State"), "{}", said[1]);
    let pinned_row = said[1].lines().find(|line| line.contains(&oldest)).unwrap();
    assert!(pinned_row.contains("pinned"), "{pinned_row}");
    let other_row = said[1].lines().find(|line| line.contains(&newest)).unwrap();
    assert!(!other_row.contains("pinned"), "{other_row}");
}

/// `/resume delete <id>` asks first (§9.11): a permission request titled
/// `Delete session <id>?` with `Delete` and `Keep`; only `Delete` deletes,
/// and a question closed unanswered keeps the session, over the wire.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn resume_delete_asks_and_deletes_only_on_delete() {
    // A question the editor closes unanswered keeps the session too.
    for (answer, deleted) in [("delete", true), ("keep", false), ("cancelled", false)] {
        let ((), harness) = run(answer, Some("openai:alpha"), async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            harness
                .store
                .save_transcript(
                    "20250101-000000-old",
                    &[Message::user("old")],
                    "openai:alpha",
                    &harness.dir.0.to_string_lossy(),
                )
                .await
                .map_err(|e| util::internal_error(e.to_string()))?;
            prompt(&cx, &sid, "/resume delete 20250101-000000-old").await?;
            Ok(())
        })
        .await;
        assert_eq!(
            harness
                .store
                .load_transcript("20250101-000000-old")
                .await
                .is_err(),
            deleted,
            "{answer}"
        );
        let client = harness.client.lock().unwrap();
        // `Keep` says nothing; `Delete` says what it deleted.
        assert_eq!(
            all_agent_text(&client).contains("Session deleted"),
            deleted,
            "{answer}"
        );
        if !deleted {
            assert_eq!(all_agent_text(&client), "", "{answer}");
        }
        assert_eq!(client.permission_requests.len(), 1, "{answer}");
        let request = &client.permission_requests[0];
        // The question's call is settled, so the editor's entry does not
        // stay pending: done on `Delete`, failed on `Keep`.
        let settled = client.updates.iter().rev().find_map(|update| match update {
            SessionUpdate::ToolCallUpdate(update)
                if update.tool_call_id == request.tool_call.tool_call_id =>
            {
                update.fields.status
            }
            _ => None,
        });
        assert_eq!(
            serde_json::to_value(settled).unwrap(),
            json!(if deleted { "completed" } else { "failed" }),
            "{answer}"
        );
        assert_eq!(
            request.tool_call.fields.title.as_deref(),
            Some("Delete session 20250101-000000-old?")
        );
        let options: Vec<(String, String)> = request
            .options
            .iter()
            .map(|option| (option.option_id.0.to_string(), option.name.clone()))
            .collect();
        assert_eq!(
            options,
            [
                ("delete".to_string(), "Delete".to_string()),
                ("keep".to_string(), "Keep".to_string())
            ]
        );
    }
}

/// `/aside` is a second agent's, never the session's: with no model it
/// answers with the side agent's problem, and with no question its usage;
/// nothing reaches the session agent's op queue either way.
#[tokio::test]
async fn an_aside_never_reaches_the_sessions_agent() {
    let (stops, harness) = run("allow", None, async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        let mut stops = Vec::new();
        for text in ["/aside why?", "/aside"] {
            let response = cx
                .send_request(PromptRequest::new(
                    sid.clone(),
                    vec![ContentBlock::Text(TextContent::new(text))],
                ))
                .block_task()
                .await?;
            stops.push(response.stop_reason);
        }
        Ok(stops)
    })
    .await;
    assert_eq!(stops, [StopReason::EndTurn, StopReason::EndTurn]);
    let client = harness.client.lock().unwrap();
    assert_eq!(
        agent_messages(&client),
        [
            "✗ No model is selected. Choose one with /model.",
            "✗ Ask a question after /aside."
        ]
    );
    let seen = harness.seen.lock().unwrap();
    assert!(seen.chats.is_empty(), "{:?}", seen.chats);
    assert!(seen.slashes.is_empty(), "{:?}", seen.slashes);
    assert!(seen.retries.is_empty(), "{:?}", seen.retries);
}

/// A server out of memory reaches the editor as the TUI's problem block
/// (§9.10): its own title, the server's words, and the way forward.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_server_out_of_memory_reaches_the_editor_as_its_own_problem() {
    let (stop, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        let response = cx
            .send_request(PromptRequest::new(
                sid,
                vec![ContentBlock::Text(TextContent::new(
                    OUT_OF_MEMORY_PROMPT.to_string(),
                ))],
            ))
            .block_task()
            .await?;
        Ok(response.stop_reason)
    })
    .await;
    assert_eq!(stop, StopReason::EndTurn);
    let client = harness.client.lock().unwrap();
    let messages: Vec<String> = client
        .updates
        .iter()
        .filter_map(|u| match u {
            SessionUpdate::AgentMessageChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) => Some(text.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(
        messages,
        ["✗ The server ran out of memory\n\
          Model does not fit under the dynamic memory ceiling.\n\
          /retry try again · /compact shrink the conversation · /model cap the context window"]
    );
}

/// A silent cut mid-turn reaches the editor as the TUI's notice (§9.9),
/// after the text held back so far and before the rest of the answer.
#[tokio::test]
async fn a_silent_cut_reaches_the_editor_as_its_notice() {
    let (stop, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        let response = cx
            .send_request(PromptRequest::new(
                sid,
                vec![ContentBlock::Text(TextContent::new(CUT_PROMPT))],
            ))
            .block_task()
            .await?;
        Ok(response.stop_reason)
    })
    .await;
    assert_eq!(stop, StopReason::EndTurn);
    let client = harness.client.lock().unwrap();
    assert_eq!(
        agent_messages(&client),
        [
            "Reading.",
            "→ The server read 4k of 9.1k tokens and dropped the rest; old tool output was shed to fit",
            "Answered."
        ]
    );
}

/// Blank text ahead of a thought holds nothing back: the thought streams at
/// once, as it did before thoughts could wait behind text.
#[tokio::test]
async fn a_thought_after_blank_text_is_not_held() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        cx.send_request(PromptRequest::new(
            sid,
            vec![ContentBlock::Text(TextContent::new(
                BLANK_THEN_THOUGHT_PROMPT,
            ))],
        ))
        .block_task()
        .await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let kinds: Vec<_> = update_kinds(&client.updates)
        .into_iter()
        .filter(|kind| matches!(*kind, "thought" | "agent"))
        .collect();
    // The thought, the answer (blank line and all), then the footer.
    assert_eq!(kinds, ["thought", "agent", "thought"]);
}

/// A reply stopped for repeating itself reaches the editor as the TUI's
/// notice (§9.9), after the text held back so far.
#[tokio::test]
async fn a_repeat_cut_reaches_the_editor_as_its_notice() {
    let (stop, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        let response = cx
            .send_request(PromptRequest::new(
                sid,
                vec![ContentBlock::Text(TextContent::new(REPEAT_CUT_PROMPT))],
            ))
            .block_task()
            .await?;
        Ok(response.stop_reason)
    })
    .await;
    assert_eq!(stop, StopReason::EndTurn);
    let client = harness.client.lock().unwrap();
    assert_eq!(
        agent_messages(&client),
        [
            "Answered.",
            "→ The reply began to repeat itself; it was stopped and about 600 tokens of the loop dropped"
        ]
    );
}

/// A cut reply that a gate then rejects is still a draft: it goes to the
/// thoughts (without the loop), the notice follows it, and the only answer is
/// the one that was accepted.
#[tokio::test]
async fn a_repeat_cut_reply_that_is_then_rejected_is_not_sent_as_the_answer() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        cx.send_request(PromptRequest::new(
            sid,
            vec![ContentBlock::Text(TextContent::new(
                REPEAT_CUT_REJECTED_PROMPT,
            ))],
        ))
        .block_task()
        .await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    assert_eq!(
        agent_messages(&client),
        [
            "→ The reply began to repeat itself; it was stopped and about 600 tokens of the loop dropped",
            "Final."
        ]
    );
    let thoughts: Vec<String> = client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentThoughtChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) => Some(text.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert!(
        thoughts[0].contains("rejected this draft")
            && thoughts[0].contains("Draft.")
            && !thoughts[0].contains("LOOP"),
        "{thoughts:?}"
    );
}

/// New text after a cut reply, with no rejection between, follows the notice:
/// the editor reads the cut text, the notice, then the new text, as the TUI
/// shows them.
#[tokio::test]
async fn text_after_a_repeat_cut_follows_its_notice() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        cx.send_request(PromptRequest::new(
            sid,
            vec![ContentBlock::Text(TextContent::new(
                REPEAT_CUT_THEN_TEXT_PROMPT,
            ))],
        ))
        .block_task()
        .await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    assert_eq!(
        agent_messages(&client),
        [
            "First.",
            "→ The reply began to repeat itself; it was stopped and about 600 tokens of the loop dropped",
            "Then."
        ]
    );
}

/// A notice the run raises between a draft and its rejection (a prompt cut, a
/// compaction) does not send the draft as the answer: the editor reads the
/// draft in the thoughts, the notice, then the accepted answer.
#[tokio::test]
async fn a_notice_before_a_rejection_never_sends_the_draft_as_a_message() {
    for (prompt, _) in NOTICE_THEN_REJECTED_PROMPTS {
        let updates = editor_updates_for(prompt).await;
        let messages = message_texts(&updates);
        assert!(
            messages.iter().all(|message| !message.contains("Draft.")),
            "{prompt}: {messages:?}"
        );
        if prompt.contains("compaction") {
            assert!(
                thought_texts(&updates)
                    .iter()
                    .any(|thought| thought.contains("Compacting")),
                "the compacting notice is a thought: {prompt}"
            );
            assert!(
                messages
                    .iter()
                    .all(|message| !message.contains("Compacting")),
                "{prompt}: {messages:?}"
            );
        }
        assert_eq!(
            messages.last().map(String::as_str),
            Some("Final."),
            "{prompt}"
        );
        assert!(
            thought_texts(&updates).iter().any(
                |thought| thought.contains("rejected this draft") && thought.contains("Draft.")
            ),
            "{prompt}"
        );
    }
}

/// Text cut for repeating itself, new text after its notice, then a rejection
/// of both (#318): the editor reads neither piece as a message, only the draft
/// in the thoughts (without the loop), the notice, then the accepted answer.
#[tokio::test]
async fn a_draft_split_by_a_repeat_cut_notice_is_never_a_message() {
    let updates = editor_updates_for(REPEAT_CUT_THEN_TEXT_REJECTED_PROMPT).await;
    let messages = message_texts(&updates);
    assert_eq!(messages.len(), 2, "{messages:?}");
    assert!(messages[0].contains("The reply began to repeat itself"));
    assert_eq!(messages[1], "Final.");
    let thoughts = thought_texts(&updates);
    assert!(
        thoughts[0].contains("First.Then.") && !thoughts[0].contains("LOOP"),
        "{thoughts:?}"
    );
}

/// A thought in the response after a cut reply follows the notice, as the TUI
/// shows it: text, notice, thought, then the new text.
#[tokio::test]
async fn a_thought_after_a_repeat_cut_follows_its_notice() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        cx.send_request(PromptRequest::new(
            sid,
            vec![ContentBlock::Text(TextContent::new(
                REPEAT_CUT_THEN_THOUGHT_PROMPT,
            ))],
        ))
        .block_task()
        .await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let kinds: Vec<_> = update_kinds(&client.updates)
        .into_iter()
        .filter(|kind| matches!(*kind, "thought" | "agent"))
        .collect();
    // The text, its notice, the thought, the new text, then the footer.
    assert_eq!(kinds, ["agent", "agent", "thought", "agent", "thought"]);
}

/// A thinking cut-off mid-turn reaches the editor as the TUI's notice (§9.9)
/// before the rest of the answer. The text streamed before the thinking is a
/// rejected draft: it goes to the thoughts, never out as a message, even
/// though a thought followed it.
#[tokio::test]
async fn a_thinking_cut_off_reaches_the_editor_as_its_notice() {
    let (stop, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        let response = cx
            .send_request(PromptRequest::new(
                sid,
                vec![ContentBlock::Text(TextContent::new(THINKING_CUT_PROMPT))],
            ))
            .block_task()
            .await?;
        Ok(response.stop_reason)
    })
    .await;
    assert_eq!(stop, StopReason::EndTurn);
    let client = harness.client.lock().unwrap();
    assert_eq!(
        agent_messages(&client),
        [
            "→ The model thought for 2.5k tokens, past its 2k limit; turned thinking off for the rest of this turn",
            "Answered."
        ]
    );
    let thoughts: Vec<String> = client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentThoughtChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) => Some(text.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    // The draft, the thought held behind it, and the turn's footer.
    assert_eq!(thoughts.len(), 3, "{thoughts:?}");
    assert!(
        thoughts[0].contains("rejected this draft") && thoughts[0].contains("Let me think."),
        "{thoughts:?}"
    );
    assert_eq!(thoughts[1], "hmm", "the held thought follows its draft");
}

/// A thought stopped where the engine has no off switch reaches the editor
/// as the TUI's notice for it: the model was told, not asked again without
/// thinking.
#[tokio::test]
async fn a_stopped_thought_the_model_was_told_of_reaches_the_editor_as_its_notice() {
    let (stop, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        let response = cx
            .send_request(PromptRequest::new(
                sid,
                vec![ContentBlock::Text(TextContent::new(THINKING_TOLD_PROMPT))],
            ))
            .block_task()
            .await?;
        Ok(response.stop_reason)
    })
    .await;
    assert_eq!(stop, StopReason::EndTurn);
    let client = harness.client.lock().unwrap();
    assert_eq!(
        agent_messages(&client),
        [
            "→ The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the loop; stopped it and told the model to act or answer",
            "Answered."
        ]
    );
}

/// Run `prompt` against the scripted agent; what the editor was sent.
async fn editor_updates_for(prompt: &'static str) -> Vec<SessionUpdate> {
    let ((), harness) = run("allow", Some("openai:alpha"), async move |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        cx.send_request(PromptRequest::new(
            sid,
            vec![ContentBlock::Text(TextContent::new(prompt))],
        ))
        .block_task()
        .await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    client.updates.clone()
}

fn thought_texts(updates: &[SessionUpdate]) -> Vec<String> {
    updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentThoughtChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) => Some(text.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn message_texts(updates: &[SessionUpdate]) -> Vec<String> {
    updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentMessageChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) => Some(text.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

const CUT_NOTICE: &str =
    "\n\n→ The model thought for 2.5k tokens, past its 2k limit; turned thinking off for the rest of this turn\n\n";

/// A reply cut at the length limit and continued keeps its first part when the
/// continuation is stopped for thinking too long (#319): only the stream that
/// was stopped is a draft, so the editor reads the first part as a message,
/// the draft in the thoughts, the notice, then the rest of the reply.
#[tokio::test]
async fn a_cut_after_a_continuation_leaves_the_earlier_reply_a_message() {
    let updates = editor_updates_for(CONTINUED_THEN_CUT_PROMPT).await;
    assert_eq!(message_texts(&updates), ["Hello wor", CUT_NOTICE, "ld!"]);
    let thoughts = thought_texts(&updates);
    assert!(
        thoughts[0].contains("rejected this draft")
            && thoughts[0].contains("ld draft")
            && !thoughts[0].contains("Hello wor"),
        "only the stopped stream is the draft: {thoughts:?}"
    );
    let order: Vec<&str> = update_kinds(&updates)
        .into_iter()
        .filter(|kind| matches!(*kind, "thought" | "agent"))
        .collect();
    assert_eq!(
        order[..4],
        ["agent", "thought", "agent", "agent"],
        "first part, draft, notice, rest: {order:?}"
    );
}

/// The first part of a continued reply is still held after a cut, because the
/// reply it joins may yet be rejected whole (a gate judges the joined text, and
/// ACP cannot take a message chunk back): the veto takes back the first part
/// with the rest, and the editor reads only the rewrite as the answer.
#[tokio::test]
async fn a_veto_after_a_cut_continuation_takes_back_the_whole_reply() {
    let updates = editor_updates_for(CONTINUED_THEN_CUT_VETOED_PROMPT).await;
    assert_eq!(message_texts(&updates), [CUT_NOTICE, "Rewritten."]);
    let thoughts = thought_texts(&updates);
    assert!(
        thoughts[0].contains("grounding rejected this draft")
            && thoughts[0].contains("Hello world!"),
        "the vetoed reply is the first part joined to the rest: {thoughts:?}"
    );
    assert!(
        thoughts[1].contains("lulu rejected this draft") && thoughts[1].contains("ld draft"),
        "the stopped stream's draft follows, as the TUI orders its rows: {thoughts:?}"
    );
}

/// The same when the retry is cut off at the length limit again and the turn
/// ends incomplete: the first part was never the answer, so it is narration,
/// in the thoughts, as the TUI and one-shot show it.
#[tokio::test]
async fn an_incomplete_turn_after_a_cut_continuation_has_no_answer_text() {
    let updates = editor_updates_for(CONTINUED_THEN_CUT_INCOMPLETE_PROMPT).await;
    let messages = message_texts(&updates);
    assert!(
        messages
            .iter()
            .all(|message| !message.contains("Hello wor")),
        "{messages:?}"
    );
    let thoughts = thought_texts(&updates);
    assert!(
        thoughts.iter().any(|thought| thought.contains("Hello wor")),
        "{thoughts:?}"
    );
}

/// Thoughts around the stopped stream's text (#319), in the order the TUI shows
/// them: the one before its text stays with the first part of the reply, then
/// the draft's notice, then the one inside the draft.
#[tokio::test]
async fn thoughts_around_a_cut_streams_text_stay_with_the_part_they_follow() {
    let updates = editor_updates_for(CONTINUED_THOUGHTS_PROMPT).await;
    assert_eq!(message_texts(&updates), ["Hello wor", CUT_NOTICE, "ld!"]);
    let thoughts = thought_texts(&updates);
    assert_eq!(thoughts[0], "t1");
    assert!(thoughts[1].contains("ld draft"), "{thoughts:?}");
    assert_eq!(
        thoughts[2], "t2",
        "the thought inside the draft follows its notice"
    );
}

/// Text, a thought, more text, then a rejection (#318): all of the text is the
/// draft, though a thought came between its pieces, and none of it is sent as
/// a message.
#[tokio::test]
async fn a_draft_split_by_a_thought_is_never_a_message() {
    let updates = editor_updates_for(TEXT_THOUGHT_TEXT_REJECTED_PROMPT).await;
    assert_eq!(message_texts(&updates), ["Final."]);
    let thoughts = thought_texts(&updates);
    assert!(thoughts[0].contains("First.Second."), "{thoughts:?}");
    assert_eq!(thoughts[1], "hmm");
}

/// A limit learned from a refusal for memory shows in `/settings` as the
/// input limit with its source, in the words `/model` and `/status` use.
#[tokio::test]
async fn settings_show_a_learned_memory_limit() {
    let model: ModelRef = "openai:memory-acp".parse().unwrap();
    agent::providers::resolve_model(&model, &Config::default()).memory_limit(Some(13_000));
    let ((), harness) = run("allow", Some("openai:memory-acp"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, "/settings").await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(
        text.contains("| Input limit | 13,000 tokens, learned from an out-of-memory refusal |"),
        "{text}"
    );
}

/// A turn that stops with a call still running settles it in the editor,
/// in the TUI's words, so no call stays in progress after the turn.
#[tokio::test]
async fn a_stop_settles_the_call_still_running() {
    let (stop, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        let response = cx
            .send_request(PromptRequest::new(
                sid,
                vec![ContentBlock::Text(TextContent::new(
                    STOPPED_MID_CALL_PROMPT,
                ))],
            ))
            .block_task()
            .await?;
        Ok(response.stop_reason)
    })
    .await;
    assert_eq!(stop, StopReason::Cancelled);
    let client = harness.client.lock().unwrap();
    assert_eq!(
        call_statuses(&client.updates, "call_9"),
        [json!("in_progress"), json!("failed")]
    );
    let stopped = client.updates.iter().any(|update| {
        matches!(update, SessionUpdate::ToolCallUpdate(update)
            if update.tool_call_id.0.as_ref() == "call_9"
                && serde_json::to_string(&update.fields)
                    .is_ok_and(|fields| fields.contains(agent::present::STEP_STOPPED)))
    });
    assert!(stopped, "the stop says why: {:?}", client.updates);
}

/// The milliseconds a settled call's title (`Run echo hi · 3ms`) reports.
fn title_ms(client: &ClientSide, call_id: &str) -> u128 {
    let ends = call_ends(client);
    let (_, fields) = ends
        .iter()
        .rfind(|(id, _)| id == call_id)
        .expect("the call ended");
    let title = fields.title.as_deref().expect("a title");
    title
        .rsplit(" · ")
        .next()
        .and_then(|time| time.strip_suffix("ms"))
        .and_then(|time| time.parse().ok())
        .unwrap_or_else(|| panic!("a time in ms: {title}"))
}

/// Run one `prompt` as the editor, answering permission requests with `decision`.
async fn prompted(prompt: &'static str, decision: &'static str) -> Harness {
    let ((), harness) = run(decision, Some("openai:alpha"), async move |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        cx.send_request(PromptRequest::new(
            sid,
            vec![ContentBlock::Text(TextContent::new(prompt))],
        ))
        .block_task()
        .await?;
        Ok(())
    })
    .await;
    harness
}

/// A call announced by its permission request counts its time from when its
/// `ToolStart` arrives, as the TUI's does, not from the request: a start that
/// comes `SLOW_APPROVAL_WAIT` after the request leaves that wait out.
#[tokio::test]
async fn a_calls_time_counts_from_its_start_not_from_its_request() {
    let harness = prompted(SLOW_APPROVAL_PROMPT, "allow").await;
    let client = harness.client.lock().unwrap();
    let ms = title_ms(&client, "call_slow");
    assert!(
        ms < SLOW_APPROVAL_WAIT.as_millis() / 2,
        "counted from the start, not the request: {ms}ms"
    );
}

/// The start usually reaches the editor's side during the wait for the
/// answer (the run sends it before the gate asks), and the call's time then
/// includes the rest of that wait, as the TUI's does: whether the start came
/// after the request (held behind it) or won the race against it.
#[tokio::test]
async fn a_start_that_arrives_during_the_wait_counts_the_wait() {
    for prompt in ["run echo hi", START_FIRST_PROMPT] {
        let harness = prompted(prompt, "allow_late").await;
        let client = harness.client.lock().unwrap();
        let ms = title_ms(&client, "call_1");
        assert!(
            ms >= LATE_ANSWER_WAIT.as_millis() * 3 / 4,
            "{prompt}: the wait is part of the call's time: {ms}ms"
        );
    }
}

/// A turn that finishes, or ends incomplete, with a call that never reported
/// a result settles it in the editor, as the TUI's step does: failed, saying
/// why, ahead of the problem (an incomplete turn) or the footer (a finished
/// one).
#[tokio::test]
async fn a_turn_that_ends_settles_the_call_that_lost_its_end() {
    for (prompt, incomplete) in LOST_END_PROMPTS {
        let harness = prompted(prompt, "allow").await;
        let client = harness.client.lock().unwrap();
        assert_eq!(
            call_statuses(&client.updates, "call_lost"),
            [json!("in_progress"), json!("failed")],
            "{prompt}"
        );
        let settled = client.updates.iter().position(|update| {
            matches!(update, SessionUpdate::ToolCallUpdate(update)
                if update.tool_call_id.0.as_ref() == "call_lost"
                    && serde_json::to_string(&update.fields)
                        .is_ok_and(|fields| fields.contains(agent::present::STEP_NO_RESULT)))
        });
        let settled =
            settled.unwrap_or_else(|| panic!("{prompt}: it says why: {:?}", client.updates));
        let after = if incomplete {
            // The problem the turn ends on.
            let ending = lost_end_ending();
            let problem = agent::present::Problem::incomplete(&ending).text(&ending.detail(), true);
            client.updates.iter().position(|update| match update {
                SessionUpdate::AgentMessageChunk(chunk) => {
                    matches!(&chunk.content, ContentBlock::Text(text) if text.text == problem)
                }
                _ => false,
            })
        } else {
            // The footer, the turn's last thought.
            client
                .updates
                .iter()
                .rposition(|update| matches!(update, SessionUpdate::AgentThoughtChunk(_)))
        };
        let after =
            after.unwrap_or_else(|| panic!("{prompt}: its last words: {:?}", client.updates));
        assert!(
            settled < after,
            "{prompt}: the step settles first: {:?}",
            update_kinds(&client.updates)
        );
    }
}

/// The agent gone with a call running settles the call, as a stop does:
/// nothing will end it, and the editor must not keep it in progress.
#[tokio::test]
async fn a_gone_agent_settles_the_call_still_running() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        let _ = cx
            .send_request(PromptRequest::new(
                sid,
                vec![ContentBlock::Text(TextContent::new(DYING_MID_CALL_PROMPT))],
            ))
            .block_task()
            .await;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    assert_eq!(
        call_statuses(&client.updates, "call_8"),
        [json!("in_progress"), json!("failed")]
    );
}

/// A session reopened from another folder replays its diffs under the folder
/// it ran in, the one its paths are relative to, not the load request's.
#[tokio::test]
async fn a_loaded_sessions_diff_names_the_folder_it_ran_in() {
    let (paths, _) = loaded_diff_paths("/elsewhere/project").await;
    assert_eq!(paths, [PathBuf::from("/elsewhere/project/src/a.rs")]);
}

/// A session saved under a relative folder (its working directory was
/// unknown) replays its diffs under the load request's folder: a diff path
/// is always absolute.
#[tokio::test]
async fn a_loaded_session_saved_under_no_known_folder_uses_the_requests() {
    let (paths, cwd) = loaded_diff_paths(".").await;
    assert_eq!(paths, [cwd.join("src/a.rs")]);
}

/// The diff paths a load replays for a session saved under `saved_in` that
/// edited `src/a.rs`, and the folder the load request named.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn loaded_diff_paths(saved_in: &'static str) -> (Vec<PathBuf>, PathBuf) {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let cwd = harness.dir.0.clone();
        let call = Part::ToolCall {
            id: "c1".into(),
            name: "edit".into(),
            args: json!({ "path": "src/a.rs" }),
        };
        let result = Part::ToolResult {
            call_id: "c1".into(),
            content: json!({
                "code": "ok",
                "summary": "EDITED src/a.rs",
                "data": { "path": "src/a.rs", "before": "let a = 1;\n", "after": "let a = 2;\n" },
            })
            .to_string()
            .into(),
        };
        let messages = vec![
            Message::user("bump a"),
            Message::new(Role::Assistant, vec![call]),
            Message::new(Role::User, vec![result]),
            Message::assistant_text("Done."),
        ];
        let id = harness
            .store
            .reserve_session_id(Path::new(saved_in))
            .await
            .map_err(|e| util::internal_error(e.to_string()))?;
        harness
            .store
            .save_transcript(&id, &messages, "openai:alpha", saved_in)
            .await
            .map_err(|e| util::internal_error(e.to_string()))?;
        cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
            .block_task()
            .await?;
        cx.send_request(LoadSessionRequest::new(id, cwd))
            .block_task()
            .await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let paths: Vec<PathBuf> = client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::ToolCallUpdate(update) => update.fields.content.as_ref(),
            _ => None,
        })
        .flatten()
        .filter_map(|content| match content {
            ToolCallContent::Diff(diff) => Some(diff.path.clone()),
            _ => None,
        })
        .collect();
    (paths, harness.dir.0.clone())
}

/// A configured provider's name as the editor lists it: a keyless local one and
/// a keyed cloud one, each model labelled `provider · id` and valued
/// `provider:id` (a name with a space included).
async fn named_providers_config() -> Config {
    let mut cfg = Config::default();
    for (name, model) in [("Local Ollama", "qwen3:latest"), ("Groq", "llama-3.3-70b")] {
        // Each provider's own loopback server lists its model: no network.
        let url = serve_model_list(model).await;
        let mut section = agent::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            base_url: Some(url),
            ..Default::default()
        };
        // Groq's model is in the config; the local server's can only come from
        // its live list (its loopback server).
        if name == "Groq" {
            section
                .models
                .insert(model.to_string(), agent::config::ModelSettings::default());
        }
        cfg.providers
            .insert(ProviderName::new(name).unwrap(), section);
    }
    cfg.set_resolved_key(
        &ProviderName::new("Groq").unwrap(),
        Some("sk-secret-CANARY-0123456789".to_string().into()),
    );
    cfg
}

/// A loopback server answering `GET /models` with one model, `id`; its base
/// URL.
async fn serve_model_list(id: &'static str) -> String {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind a model-list listener");
    let addr = listener.local_addr().expect("listener address");
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let _ = socket.read(&mut buf).await;
                let body = format!(r#"{{"data":[{{"id":"{id}"}}]}}"#);
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            });
        }
    });
    format!("http://{addr}/v1")
}

/// The (value, label) pairs of the select option `id`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn select_choices(options: &[SessionConfigOption], id: &str) -> Vec<(String, String)> {
    let option = options
        .iter()
        .find(|o| o.id.0.as_ref() == id)
        .unwrap_or_else(|| panic!("{id} option"));
    let choices = serde_json::to_value(option).unwrap()["options"].clone();
    choices
        .as_array()
        .unwrap_or_else(|| panic!("{id} choices: {choices}"))
        .iter()
        .map(|choice| {
            (
                choice["value"].as_str().unwrap().to_string(),
                choice["name"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// With a keyless local provider and a keyed cloud one, `session/new`
/// advertises a model select with both providers' models, labelled by provider;
/// choosing a model of the one with a space in its name works over the wire,
/// reaches the agent whole and is saved as the default, and the saved config
/// holds no key.
#[tokio::test]
async fn every_named_providers_models_are_offered_and_a_switch_is_saved_without_keys() {
    let ((advertised, after), harness) = run_with(
        named_providers_config().await,
        "manual",
        "allow",
        Some("Groq:llama-3.3-70b"),
        async |cx, harness| {
            let response = cx
                .send_request(InitializeRequest::new(ProtocolVersion::V1))
                .block_task()
                .await?;
            drop(response);
            let advertised = cx
                .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?;
            let after = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    advertised.session_id.clone(),
                    "model",
                    "Local Ollama:qwen3:latest",
                ))
                .block_task()
                .await?;
            Ok((advertised.config_options.unwrap_or_default(), after))
        },
    )
    .await;
    assert_eq!(
        select_choices(&advertised, "model"),
        [
            (
                "Groq:llama-3.3-70b".to_string(),
                "Groq · llama-3.3-70b".to_string()
            ),
            (
                "Local Ollama:qwen3:latest".to_string(),
                "Local Ollama · qwen3:latest".to_string()
            ),
        ]
    );
    assert_eq!(
        option_value(&after.config_options, "model"),
        "Local Ollama:qwen3:latest"
    );
    let saved = std::fs::read_to_string(harness.dir.0.join("config.yaml"))
        .expect("the default model was saved");
    let saved_config = agent::config::read_config_file(&harness.dir.0.join("config.yaml"))
        .expect("the saved config reads");
    assert_eq!(
        saved_config.model.map(|model| model.to_string()).as_deref(),
        Some("Local Ollama:qwen3:latest"),
        "the chosen model is the saved default"
    );
    assert!(
        !saved.contains("sk-secret") && !saved.contains("api_key"),
        "no key reaches the saved config: {saved}"
    );
}

/// A server config whose `openai` provider names the llama.cpp engine, which has
/// an independent thinking switch recorded and reads an effort level, so both
/// are settings there.
fn llamacpp_config() -> Config {
    let mut cfg = Config::default();
    let mut provider = agent::ProviderConfig {
        effort_levels: Some(openai_levels()),
        ..Default::default()
    };
    provider
        .models
        .insert("alpha".to_string(), agent::config::ModelSettings::default());
    provider.engine = Some(agent::model::EngineChoice::Named(
        agent::model::Engine::LlamaCpp,
    ));
    cfg.providers.insert(ProviderName::openai(), provider);
    cfg
}

/// The ids of the config options, in the order the editor lists them.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn option_ids(options: &[SessionConfigOption]) -> Vec<String> {
    options.iter().map(|o| o.id.0.to_string()).collect()
}

/// On an engine with a thinking switch the editor gets a `thinking` option
/// before the `effort` one; turning it off applies at once to that session,
/// keeps the effort option listed (and its level), and `/thinking` and
/// `/settings` say it in the words every frontend uses.
#[tokio::test]
async fn thinking_is_its_own_option_where_the_engine_has_a_switch() {
    let (options, harness) = run_with(
        llamacpp_config(),
        "manual",
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &sid, "/effort high").await?;
            let options = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    sid.clone(),
                    "thinking",
                    "off",
                ))
                .block_task()
                .await?
                .config_options;
            prompt(&cx, &sid, "/thinking").await?;
            prompt(&cx, &sid, "/effort low").await?;
            prompt(&cx, &sid, "/settings").await?;
            Ok(options)
        },
    )
    .await;
    let ids = option_ids(&options);
    let at = |id: &str| ids.iter().position(|known| known == id).unwrap();
    assert!(at("thinking") < at("effort"), "{ids:?}");
    assert_eq!(option_value(&options, "thinking"), "off");
    assert_eq!(
        option_value(&options, "effort"),
        "high",
        "the effort is kept while thinking is off"
    );
    assert!(harness
        .seen
        .lock()
        .unwrap()
        .settings
        .iter()
        .any(|setting| setting.ends_with("=thinking=off")));
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains("| current | off |"), "{text}");
    assert!(
        text.contains("Saved as default: effort low for openai; it applies when thinking is on"),
        "{text}"
    );
    assert!(text.contains("| Reasoning | Thinking: off |"), "{text}");
}

/// Where the engine has no switch recorded there is no `thinking` option, a
/// request to turn it off is refused with the reason, `/thinking` says so
/// instead of picking a level, and `/settings` shows only the effort.
#[tokio::test]
async fn thinking_is_refused_where_the_engine_has_no_switch() {
    let (refusal, harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        let refusal = cx
            .send_request(SetSessionConfigOptionRequest::new(
                sid.clone(),
                "thinking",
                "off",
            ))
            .block_task()
            .await;
        prompt(&cx, &sid, "/thinking off").await?;
        prompt(&cx, &sid, "/thinking").await?;
        prompt(&cx, &sid, "/settings").await?;
        Ok(refusal.is_err())
    })
    .await;
    assert!(refusal, "the option is refused");
    assert!(
        harness
            .seen
            .lock()
            .unwrap()
            .settings
            .iter()
            .all(|setting| !setting.contains("thinking")),
        "nothing reaches the agent"
    );
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(
        text.matches(agent::present::THINKING_UNSUPPORTED).count() >= 2,
        "{text}"
    );
    assert!(text.contains("| Reasoning | Effort: low |"), "{text}");
}

/// A provider with no effort levels (its protocol cannot be resolved) has no
/// effort to claim: `/settings` shows no Reasoning row for it, not `effort:
/// low`, the same as the status line.
#[tokio::test]
async fn settings_shows_no_effort_for_a_provider_without_effort_levels() {
    let mut cfg = Config::default();
    let mut provider = agent::ProviderConfig::default();
    provider
        .models
        .insert("alpha".to_string(), agent::config::ModelSettings::default());
    cfg.providers
        .insert(ProviderName::new("Stray").unwrap(), provider);
    let ((), harness) = run_with(
        cfg,
        "manual",
        "allow",
        Some("Stray:alpha"),
        async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &sid, "/settings").await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(
        text.contains("| Permission mode |"),
        "the table is shown: {text}"
    );
    assert!(!text.contains("| Reasoning |"), "{text}");
    assert!(!text.contains("Effort: low"), "{text}");
}

/// An engine that config does not name is detected in the background. When
/// the agent reports it (a gauge refresh after detection), the editor is sent
/// the refreshed option list, now with a `thinking` option, once: a refresh
/// that changes nothing sends nothing.
#[tokio::test]
async fn the_thinking_option_is_announced_when_a_detected_engine_lands() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let models = serde_json::json!({
        "object": "list",
        "data": [{"id": "alpha", "object": "model", "owned_by": "omlx", "max_model_len": 8192}]
    })
    .to_string();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = vec![0_u8; 8192];
            let _ = socket.read(&mut buf).await;
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{models}",
                models.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    let mut cfg = Config::default();
    let mut provider = agent::ProviderConfig {
        base_url: Some(base_url.clone()),
        ..Default::default()
    };
    provider
        .models
        .insert("alpha".to_string(), agent::config::ModelSettings::default());
    cfg.providers.insert(ProviderName::openai(), provider);
    let detect_at = base_url.clone();
    let ((before, after_repeat), harness) = run_with(
        cfg,
        "manual",
        "allow",
        Some("openai:alpha"),
        async move |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            let usage = || AgentEvent::ContextUsage {
                used_tokens: 0,
                window_tokens: 0,
                split: agent::ContextSplit::default(),
            };
            let thinking_updates = |harness: &Harness| {
                harness
                    .client
                    .lock()
                    .unwrap()
                    .updates
                    .iter()
                    .filter(|update| {
                        matches!(
                            update,
                            SessionUpdate::ConfigOptionUpdate(update)
                                if option_ids(&update.config_options).contains(&"thinking".to_string())
                        )
                    })
                    .count()
            };
            // Not detected yet: a gauge refresh changes nothing.
            harness.events.upgrade().unwrap().send(usage()).await.unwrap();
            prompt(&cx, &sid, "hello").await?;
            let before = thinking_updates(harness);
            // The engine is detected (as the agent's background reading does),
            // then the agent reports it.
            let found = agent::providers::ensure_detected(
                agent::model::BackendProtocol::OpenAi,
                &detect_at,
                None,
                agent::model::EngineChoice::Auto,
                false,
            )
            .await;
            assert_eq!(found, agent::model::Engine::Omlx);
            harness.events.upgrade().unwrap().send(usage()).await.unwrap();
            // A second refresh finds nothing new to say.
            harness.events.upgrade().unwrap().send(usage()).await.unwrap();
            // A turn through the agent: its events follow the refreshes in
            // the router's one stream, so all three were handled by its end.
            prompt(&cx, &sid, "hello").await?;
            Ok((before, thinking_updates(harness)))
        },
    )
    .await;
    drop(harness);
    assert_eq!(before, 0, "nothing to announce before the engine is found");
    assert_eq!(after_repeat, 1, "announced once, not once per refresh");
}

/// `/thinking off` saves the state for the model's provider, beside its
/// effort, as the TUI's does.
#[tokio::test]
async fn thinking_saves_the_default() {
    let (config_file, harness) = run_with(
        llamacpp_config(),
        "manual",
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &sid, "/thinking off").await?;
            Ok(harness.dir.0.join("config.yaml"))
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(
        text.contains("Saved as default: thinking off for openai"),
        "{text}"
    );
    assert_eq!(harness.seen.lock().unwrap().refreshes, 1);
    let saved = std::fs::read_to_string(&config_file).expect("the default is saved");
    assert!(saved.contains("thinking-switch"), "{saved}");
    assert!(
        saved.contains("      openai: 'off'\n") || saved.contains("      openai: off\n"),
        "{saved}"
    );
}

/// A save that has to wait for another process's save of the config file does
/// not stall the server: the wait happens on a blocking thread, so other tasks
/// keep running while a `/mode` save is held up.
#[tokio::test]
async fn a_save_waiting_for_the_config_lock_does_not_stall_the_runtime() {
    use std::sync::atomic::{AtomicU64, Ordering};
    let longest_gap_ms = Arc::new(AtomicU64::new(0));
    let ticker = {
        let longest_gap_ms = longest_gap_ms.clone();
        tokio::spawn(async move {
            let mut last = std::time::Instant::now();
            loop {
                tokio::time::sleep(Duration::from_millis(20)).await;
                let gap = u64::try_from(last.elapsed().as_millis()).unwrap_or(u64::MAX);
                longest_gap_ms.fetch_max(gap, Ordering::Relaxed);
                last = std::time::Instant::now();
            }
        })
    };
    let ((), _harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        // Another process is saving: the lock is held for a while, then freed.
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(agent::config::lock_path(&harness.dir.0.join("config.yaml")))
            .expect("the lock file opens");
        lock.lock().expect("the lock is free");
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(800));
            drop(lock);
        });
        prompt(&cx, &sid, "/mode bypass").await?;
        release.join().expect("the lock holder ends");
        Ok(())
    })
    .await;
    // Let the ticker take its turn after the save, so a stall shows in its gaps.
    tokio::time::sleep(Duration::from_millis(60)).await;
    ticker.abort();
    let gap = longest_gap_ms.load(Ordering::Relaxed);
    assert!(
        gap < 400,
        "the runtime stood still for {gap} ms while a save waited for the lock"
    );
}

/// A server config whose `openai` provider names the oMLX engine, which has a
/// thinking switch and ignores an effort hint (measured, #356).
fn omlx_config() -> Config {
    let mut cfg = llamacpp_config();
    if let Some(provider) = cfg.providers.get_mut(&ProviderName::openai()) {
        provider.engine = Some(agent::model::EngineChoice::Named(
            agent::model::Engine::Omlx,
        ));
    }
    cfg
}

/// #356: on an engine that ignores the effort hint the editor gets no `effort`
/// option (only `thinking`), `/effort` says why and changes nothing, and
/// `/settings` shows only the thinking.
#[tokio::test]
async fn effort_is_not_offered_where_the_engine_ignores_it() {
    let (options, harness) = run_with(
        omlx_config(),
        "manual",
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &sid, "/effort high").await?;
            prompt(&cx, &sid, "/settings").await?;
            // A stale editor list may still send the option: refused with the reason.
            let stale = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    sid.clone(),
                    "effort",
                    "high",
                ))
                .block_task()
                .await;
            assert!(stale.is_err(), "an effort is refused where it is ignored");
            let options = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    sid.clone(),
                    "thinking",
                    "off",
                ))
                .block_task()
                .await?
                .config_options;
            Ok(options)
        },
    )
    .await;
    let ids = option_ids(&options);
    assert!(ids.iter().any(|id| id == "thinking"), "{ids:?}");
    assert!(!ids.iter().any(|id| id == "effort"), "{ids:?}");
    assert!(!harness
        .seen
        .lock()
        .unwrap()
        .settings
        .iter()
        .any(|setting| setting.contains("=effort=")));
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(
        text.contains(agent::present::EFFORT_IGNORED),
        "the command says why: {text}"
    );
    assert!(!text.contains("effort:"), "{text}");
}

/// #356, line 2: the editor's `effort` select lists the model's published
/// levels; a level kept from another model shows as the nearest it takes (the
/// select never holds a value that is not an option), and `/effort` refuses
/// the others naming the ones it has.
#[tokio::test]
async fn effort_options_are_the_models_published_levels() {
    let mut cfg = llamacpp_config();
    // A default the model lacks: the select must show the nearest it takes.
    cfg.set_effort(&ProviderName::openai(), "high");
    if let Some(provider) = cfg.providers.get_mut(&ProviderName::openai()) {
        provider.base_url = Some("http://127.0.0.1:9/acp-effort-listed".to_string());
    }
    agent::providers::engine::seed_listed_effort_levels(
        agent::BackendProtocol::OpenAi,
        &agent::providers::resolver::resolved_base_url(&ProviderName::openai(), &cfg),
        "alpha",
        vec!["low", "medium", "xhigh"],
    );
    let (options, harness) = run_with(
        cfg,
        "manual",
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &sid, "/effort max").await?;
            let options = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    sid.clone(),
                    "thinking",
                    "on",
                ))
                .block_task()
                .await?
                .config_options;
            Ok(options)
        },
    )
    .await;
    let effort = options
        .iter()
        .find(|option| option.id.0.as_ref() == "effort")
        .expect("an effort option");
    let choices = format!("{:?}", effort.kind);
    for level in ["low", "medium", "xhigh"] {
        assert!(choices.contains(level), "{level}: {choices}");
    }
    for level in ["none", "high", "max"] {
        assert!(
            !choices.contains(&format!("\"{level}\"")),
            "{level}: {choices}"
        );
    }
    // The configured `high` is not one of them: it shows as `medium`, the level
    // the request sends.
    assert_eq!(option_value(&options, "effort"), "medium");
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains("low, medium, xhigh"), "{text}");
    assert!(
        harness
            .seen
            .lock()
            .unwrap()
            .settings
            .iter()
            .all(|setting| !setting.contains("=effort=")),
        "nothing reaches the agent"
    );
}

/// The `OpenAI` protocol's levels, declared by the test providers: lulu offers
/// and sends an effort only for levels it can back (#356).
fn openai_levels() -> Vec<String> {
    agent::providers::effort_level_names(agent::BackendProtocol::OpenAi)
        .into_iter()
        .map(String::from)
        .collect()
}

/// #356, line 4: an engine that reads the hint but whose levels lulu cannot
/// tell (nothing published, nothing declared) gets no `effort` option; `/effort`
/// and a stale request say how to get one; declaring levels lists them.
#[tokio::test]
async fn effort_is_not_offered_where_lulu_cannot_back_it() {
    let mut cfg = llamacpp_config();
    if let Some(provider) = cfg.providers.get_mut(&ProviderName::openai()) {
        provider.effort_levels = None;
    }
    let (options, harness) = run_with(
        cfg,
        "manual",
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &sid, "/effort high").await?;
            let stale = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    sid.clone(),
                    "effort",
                    "high",
                ))
                .block_task()
                .await;
            assert!(stale.is_err(), "a level nothing backs is refused");
            let options = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    sid.clone(),
                    "thinking",
                    "on",
                ))
                .block_task()
                .await?
                .config_options;
            Ok(options)
        },
    )
    .await;
    let ids = option_ids(&options);
    assert!(ids.iter().any(|id| id == "thinking"), "{ids:?}");
    assert!(!ids.iter().any(|id| id == "effort"), "{ids:?}");
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains(agent::present::EFFORT_UNKNOWN), "{text}");
    assert!(
        harness
            .seen
            .lock()
            .unwrap()
            .settings
            .iter()
            .all(|setting| !setting.contains("=effort=")),
        "nothing reaches the agent"
    );
}

/// A gate that rewrites a call's arguments reaches the editor: the question
/// about the call, which may overtake the rewrite, names what would run, and
/// the rewrite is a `tool_call_update` with the new title and the raw input
/// that run, before the call ends.
#[tokio::test]
async fn a_rewritten_call_is_updated_in_the_editor_with_its_new_title_and_input() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, REWRITE_THEN_ASK_PROMPT).await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let started = client.updates.iter().find_map(|update| match update {
        SessionUpdate::ToolCall(call) if call.tool_call_id.0.as_ref() == "call_rw" => Some(call),
        _ => None,
    });
    let started = started.expect("the call was announced");
    assert!(started.title.contains("a.txt"), "{}", started.title);
    assert_eq!(
        started.raw_input,
        Some(json!({ "path": "a.txt" })),
        "the editor was first told the model's arguments"
    );
    let updates: Vec<(String, ToolCallUpdateFields)> = call_ends(&client)
        .into_iter()
        .filter(|(id, _)| id == "call_rw")
        .collect();
    let request = client.permission_requests.first().expect("the question");
    let asked = request
        .tool_call
        .fields
        .title
        .as_deref()
        .unwrap_or_default();
    assert!(
        asked.contains("docs/b.txt"),
        "the question is never stale: {asked}"
    );
    assert_eq!(
        request.tool_call.fields.raw_input,
        Some(json!({ "path": "docs/b.txt" }))
    );
    let renamed_at = updates
        .iter()
        .position(|(_, fields)| fields.raw_input.is_some())
        .expect("the rewrite is an update");
    let (_, renamed) = &updates[renamed_at];
    assert!(
        renamed
            .title
            .as_deref()
            .is_some_and(|title| title.contains("docs/b.txt")),
        "{:?}",
        renamed.title
    );
    assert_eq!(renamed.raw_input, Some(json!({ "path": "docs/b.txt" })));
    assert!(
        renamed.status.is_none(),
        "a rename does not end the call: {:?}",
        renamed.status
    );
    assert!(
        updates[renamed_at + 1..]
            .iter()
            .any(|(_, fields)| fields.status.is_some()),
        "the end of the call is a later update than the rename"
    );
}

/// `/plugins` lists the rows the sheets draw, as text: each plugin with its
/// state in the skills sheet's words, its folder, and its hooks.
#[tokio::test]
async fn plugins_lists_the_sheets_rows_and_a_filter_narrows_them() {
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        write_project_plugin(&harness.dir.0, "acp-alpha");
        write_project_plugin(&harness.dir.0, "acp-beta");
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, "/plugins").await?;
        prompt(&cx, &sid, "/plugins beta").await?;
        prompt(&cx, &sid, "/plugins nothing-like-it").await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains("### acp-alpha"), "{text}");
    assert!(text.contains("### acp-beta"), "{text}");
    assert!(
        text.contains("Asks before it loads · .lulu/plugins/acp-alpha"),
        "{text}"
    );
    assert!(
        text.contains("Project plugins ask before they load"),
        "{text}"
    );
    assert!(
        text.contains("No plugin has \"nothing-like-it\" in its name."),
        "{text}"
    );
    assert_eq!(
        text.matches("### acp-alpha").count(),
        1,
        "the filtered list leaves acp-alpha out"
    );
}

/// The config `mcp` holding one server the user configured, `mine`, that is
/// owed the key `MINE_KEY`.
fn config_with_a_keyed_server() -> Config {
    let mut cfg = Config::default();
    cfg.capabilities.insert(
        "mcp".to_string(),
        agent::config::schema::CapabilityEntry {
            enabled: true,
            configurations: [(
                "servers".to_string(),
                serde_json::json!({"mine": {"transport": "stdio", "command": "my-server",
                    "secrets": [{"env": "MINE_KEY", "label": "Mine key",
                                 "url": "https://example.com/keys"}]}}),
            )]
            .into_iter()
            .collect(),
        },
    );
    cfg
}

/// A key an MCP server is owed is a setting of the server in the config
/// options: the option lists its state in the words `/status` prints and says
/// how to set it in a terminal. It never takes the key: a value sent through
/// the editor is refused with nothing written, and the refusal does not hold
/// it. `check` reads the keyring again (the key was set in a terminal), and
/// `forget` clears a kept key through the one shared op.
#[tokio::test]
async fn a_servers_key_is_a_config_option_that_takes_no_key_and_forgets() {
    use agent::credentials::{CredentialStore as _, MemoryStore, SecretString};
    use agent::server_keys::KeyBook;
    const VALUE: &str = "srch-0123456789abcdef-THE-KEY";
    const OPTION: &str = "key:mcp:mine:MINE_KEY";
    const ACCOUNT: &str = "mcp:mine:MINE_KEY";
    let store = Arc::new(MemoryStore::new());
    let kept = store.clone();
    let ((opened, refusal, after_refusal, checked, forgot), _) = run_with(
        config_with_a_keyed_server(),
        "manual",
        "allow",
        Some("openai:alpha"),
        async move |cx, harness| {
            harness.state.set_server_keys(KeyBook::new(store.clone()));
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            let session = cx
                .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?;
            let sid = session.session_id;
            let opened = session.config_options.unwrap_or_default();
            let refusal = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    sid.clone(),
                    OPTION,
                    VALUE,
                ))
                .block_task()
                .await
                .err()
                .map(|error| format!("{error:?}"));
            let after_refusal = store.get(ACCOUNT).unwrap().is_some();
            // Set in a terminal (`lulu keys set`), then checked from the editor.
            store
                .set(ACCOUNT, &SecretString::from(VALUE.to_string()))
                .unwrap();
            let checked = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    sid.clone(),
                    OPTION,
                    "check",
                ))
                .block_task()
                .await?
                .config_options;
            let forgot = cx
                .send_request(SetSessionConfigOptionRequest::new(sid, OPTION, "forget"))
                .block_task()
                .await?
                .config_options;
            Ok((opened, refusal, after_refusal, checked, forgot))
        },
    )
    .await;

    let word = |options: &[SessionConfigOption]| option_value(options, OPTION);
    assert_eq!(word(&opened), "missing");
    assert_eq!(word(&checked), "set");
    assert_eq!(word(&forgot), "missing");

    let refusal = refusal.expect("a key sent as the value is refused");
    assert!(
        refusal.contains("Nothing was saved: lulu takes no key through the editor."),
        "{refusal}"
    );
    assert!(
        refusal.contains(r#"lulu keys set \"mcp:mine:MINE_KEY\""#),
        "{refusal}"
    );
    assert!(!refusal.contains(VALUE) && !refusal.contains("0123456789abcdef"));
    assert!(!after_refusal, "the refused key was not written");

    let option = opened
        .iter()
        .find(|option| option.id.0.as_ref() == OPTION)
        .unwrap();
    let wire = serde_json::to_value(option).unwrap();
    assert_eq!(wire["name"], "Mine key (mine)");
    assert_eq!(
        wire["description"],
        "Get a key at example.com. Set it in a terminal with \
         `lulu keys set \"mcp:mine:MINE_KEY\"` (it reads the key hidden), then check again."
    );
    assert_eq!(
        select_choices(&opened, OPTION),
        [
            ("missing".to_string(), "key missing: Mine key".to_string()),
            ("check".to_string(), "Check the keyring again".to_string()),
        ],
        "nothing to forget while none is kept"
    );
    assert_eq!(
        select_choices(&checked, OPTION),
        [
            ("set".to_string(), "key set: Mine key".to_string()),
            ("check".to_string(), "Check the keyring again".to_string()),
            ("forget".to_string(), "Forget the key".to_string()),
        ],
        "the choices say it in /status's words"
    );
    for options in [&opened, &checked, &forgot] {
        let everything = serde_json::to_string(options).unwrap();
        assert!(!everything.contains(VALUE) && !everything.contains("0123456789abcdef"));
    }
    assert!(kept.get(ACCOUNT).unwrap().is_none(), "forget cleared it");
}

/// A store that leaves the OS keyring alone by the person's choice
/// (`key_store: env`), and holds nothing.
struct KeyringOff;

impl agent::credentials::CredentialStore for KeyringOff {
    fn get(
        &self,
        _account: &str,
    ) -> Result<Option<agent::credentials::SecretString>, agent::credentials::CredentialError> {
        Err(agent::credentials::CredentialError::Off("off".to_string()))
    }

    fn set(
        &self,
        account: &str,
        _secret: &agent::credentials::SecretString,
    ) -> Result<(), agent::credentials::CredentialError> {
        self.get(account).map(|_| ())
    }

    fn delete(&self, account: &str) -> Result<(), agent::credentials::CredentialError> {
        self.get(account).map(|_| ())
    }

    fn is_available(&self) -> bool {
        false
    }

    fn off_because(&self) -> Option<&str> {
        Some("key_store: env")
    }
}

/// Where the keyring is off by choice a server's key is read from lulu's
/// environment (here the variable the user's config maps it to): its option
/// has one choice, where it comes from and whether it is set, offers no
/// keyring to check nor key to forget, and says to export the variable; a key
/// sent as the value, and `forget`, are refused with the variable named.
#[tokio::test]
async fn a_servers_key_under_env_is_one_read_only_choice_that_names_its_variable() {
    use agent::server_keys::KeyBook;
    const VALUE: &str = "srch-0123456789abcdef-THE-KEY";
    const OPTION: &str = "key:mcp:mine:MINE_KEY";
    const SOURCE: &str = "LULU_ACP_ENVTEST_MINE_KEY";
    std::env::remove_var(SOURCE);
    let mut cfg = config_with_a_keyed_server();
    cfg.set_capability_config_value(
        "mcp",
        "secret_env",
        serde_json::json!({"mine": {"MINE_KEY": SOURCE}}),
    );
    let ((opened, sent, forgotten, checked), _) = run_with(
        cfg,
        "manual",
        "allow",
        Some("openai:alpha"),
        async move |cx, harness| {
            harness
                .state
                .set_server_keys(KeyBook::new(Arc::new(KeyringOff)));
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            let session = cx
                .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?;
            let sid = session.session_id;
            let opened = session.config_options.unwrap_or_default();
            let ask = async |value: &'static str| {
                cx.send_request(SetSessionConfigOptionRequest::new(
                    sid.clone(),
                    OPTION,
                    value,
                ))
                .block_task()
                .await
                .map(|answered| answered.config_options)
                .map_err(|error| format!("{error:?}"))
            };
            let sent = ask(VALUE).await;
            let forgotten = ask("forget").await;
            let checked = ask("check").await;
            Ok((opened, sent, forgotten, checked))
        },
    )
    .await;

    let words = format!("From ${SOURCE} · not set — export it before starting lulu");
    assert_eq!(
        select_choices(&opened, OPTION),
        [("missing".to_string(), words)],
        "nothing to check or forget"
    );
    let option = opened
        .iter()
        .find(|option| option.id.0.as_ref() == OPTION)
        .unwrap();
    let wire = serde_json::to_value(option).unwrap();
    assert_eq!(wire["name"], "Mine key (mine)");
    assert_eq!(
        wire["description"],
        format!(
            "Get a key at example.com. Export {SOURCE} before you start lulu: a server's key is \
             read from lulu's environment when the server starts."
        )
    );
    let sent = sent.expect_err("a key sent as the value is refused");
    assert!(
        sent.contains(&format!("Export {SOURCE} before you start lulu")),
        "{sent}"
    );
    assert!(
        !sent.contains("lulu keys set") && !sent.contains(VALUE),
        "{sent}"
    );
    let forgotten = forgotten.expect_err("nothing to forget is a refusal");
    assert!(forgotten.contains(&format!("${SOURCE}")), "{forgotten}");
    assert!(
        checked.is_ok(),
        "a check of an environment that cannot change is no error"
    );
}

/// Where the keyring is off by choice a plugin's key is read from nothing
/// until the person allows it: its option says so and has the choice `use`
/// (`Use $VAR`), the one act that writes the mapping to the user's config, after
/// which the option says where it is read from and offers `stop` to take it
/// back. The editor sending `use` for a key that waits for nothing is refused.
#[tokio::test]
async fn a_plugins_key_under_env_waits_for_use_and_stop_takes_it_back() {
    use agent::server_keys::KeyBook;
    const OPTION: &str = "key:mcp:acp-env/acp-env:ENV_KEY";
    let ((opened, used, stopped, config_after_use, config_after_stop), _) = run_with(
        Config::default(),
        "manual",
        "allow",
        Some("openai:alpha"),
        async move |cx, harness| {
            harness
                .state
                .set_server_keys(KeyBook::new(Arc::new(KeyringOff)));
            harness
                .state
                .set_workspace_dirs(vec![harness.dir.0.clone()]);
            let dir = write_project_plugin(&harness.dir.0, "acp-env");
            std::fs::write(
                dir.join("mcp.json"),
                r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
                    "mcpServers":{"acp-env":{"type":"stdio","command":"server"}}}"#,
            )
            .unwrap();
            std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
            std::fs::write(
                dir.join("dev.lulu/hooks.json"),
                r#"{"protocol":1,"secrets":[{"server":"acp-env","env":"ENV_KEY","label":"Env key"}]}"#,
            )
            .unwrap();
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            let session = cx
                .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?;
            let sid = session.session_id;
            let opened = session.config_options.unwrap_or_default();
            let ask = async |value: &'static str| {
                cx.send_request(SetSessionConfigOptionRequest::new(
                    sid.clone(),
                    OPTION,
                    value,
                ))
                .block_task()
                .await
                .map(|answered| answered.config_options)
                .map_err(|error| format!("{error:?}"))
            };
            let used = ask("use").await;
            let config_after_use = harness
                .state
                .current_config()
                .capability_config_value("mcp", "secret_env")
                .cloned();
            let stopped = ask("stop").await;
            let config_after_stop = harness
                .state
                .current_config()
                .capability_config_value("mcp", "secret_env")
                .cloned();
            Ok((opened, used, stopped, config_after_use, config_after_stop))
        },
    )
    .await;

    assert_eq!(
        select_choices(&opened, OPTION),
        [
            (
                "missing".to_string(),
                "Not read until you allow it: Use $ENV_KEY".to_string()
            ),
            ("use".to_string(), "Use $ENV_KEY".to_string()),
        ]
    );
    let used = used.expect("allowing is accepted");
    assert_eq!(
        select_choices(&used, OPTION),
        [
            (
                "missing".to_string(),
                "From $ENV_KEY · not set — export it before starting lulu".to_string()
            ),
            ("stop".to_string(), "Stop using $ENV_KEY".to_string()),
        ]
    );
    assert_eq!(
        config_after_use,
        Some(serde_json::json!({"acp-env/acp-env": {"ENV_KEY": "ENV_KEY"}}))
    );
    stopped.expect("taking it back is accepted");
    assert_eq!(config_after_stop, None);
}

/// `/plugins` lists, under a plugin whose server is owed a key, the key's
/// state in the words `/status` prints: a missing one is said there.
#[tokio::test]
async fn plugins_says_a_plugins_missing_key_under_it() {
    use agent::credentials::MemoryStore;
    use agent::server_keys::KeyBook;
    let ((), harness) = run("allow", Some("openai:alpha"), async |cx, harness| {
        harness
            .state
            .set_server_keys(KeyBook::new(Arc::new(MemoryStore::new())));
        let dir = write_project_plugin(&harness.dir.0, "acp-keyed");
        std::fs::write(
            dir.join("mcp.json"),
            r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
                "mcpServers":{"local":{"type":"stdio","command":"server"}}}"#,
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
        std::fs::write(
            dir.join("dev.lulu/hooks.json"),
            r#"{"protocol":1,"secrets":[{"server":"local","env":"SEARCH_API_KEY",
                "label":"Search API key","url":"https://example.com/keys"}]}"#,
        )
        .unwrap();
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        prompt(&cx, &sid, "/plugins acp-keyed").await?;
        Ok(())
    })
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains("### acp-keyed"), "{text}");
    assert!(text.contains("\nkey missing: Search API key\n"), "{text}");
}

/// A key a plugin's server is owed is named for the server as the transcript
/// and `/status` name it: the plugin's main server (named like its plugin) by
/// the plugin's name, another by `plugin/server`, and, when the user
/// configured a server of the plugin's name, which keeps it, the plugin's main
/// server by `plugin/plugin`. The option's id keeps the server's id: it is
/// the key's account.
#[tokio::test]
async fn a_plugin_servers_key_option_is_named_for_the_server_as_the_model_sees_it() {
    use agent::credentials::MemoryStore;
    use agent::server_keys::KeyBook;
    let keyed_plugin = |workspace: &Path| {
        let dir = write_project_plugin(workspace, "acp-exa");
        std::fs::write(
            dir.join("mcp.json"),
            r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
                "mcpServers":{"acp-exa":{"type":"stdio","command":"server"},
                              "other":{"type":"stdio","command":"server"}}}"#,
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
        std::fs::write(
            dir.join("dev.lulu/hooks.json"),
            r#"{"protocol":1,"secrets":[
                {"server":"acp-exa","env":"EXA_KEY","label":"Exa key"},
                {"server":"other","env":"OTHER_KEY","label":"Other key"}]}"#,
        )
        .unwrap();
    };
    let names = |options: &[SessionConfigOption]| -> Vec<(String, String)> {
        options
            .iter()
            .filter(|option| option.id.0.starts_with("key:mcp:acp-exa/"))
            .map(|option| {
                let value = serde_json::to_value(option).unwrap();
                (
                    option.id.0.to_string(),
                    value["name"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    };
    let pair = |id: &str, name: &str| (id.to_owned(), name.to_owned());

    let (opened, _) = run("allow", Some("openai:alpha"), async move |cx, harness| {
        harness
            .state
            .set_server_keys(KeyBook::new(Arc::new(MemoryStore::new())));
        harness
            .state
            .set_workspace_dirs(vec![harness.dir.0.clone()]);
        keyed_plugin(&harness.dir.0);
        let session = {
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            cx.send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?
        };
        Ok(session.config_options.unwrap_or_default())
    })
    .await;
    assert_eq!(
        names(&opened),
        [
            pair("key:mcp:acp-exa/acp-exa:EXA_KEY", "Exa key (acp-exa)"),
            pair(
                "key:mcp:acp-exa/other:OTHER_KEY",
                "Other key (acp-exa/other)"
            ),
        ]
    );

    let mut cfg = config_with_a_keyed_server();
    cfg.capabilities
        .get_mut("mcp")
        .unwrap()
        .configurations
        .insert(
            "servers".to_string(),
            serde_json::json!({"acp-exa": {"transport": "stdio", "command": "mine"}}),
        );
    let ((opened,), _) = run_with(
        cfg,
        "manual",
        "allow",
        Some("openai:alpha"),
        async move |cx, harness| {
            harness
                .state
                .set_server_keys(KeyBook::new(Arc::new(MemoryStore::new())));
            harness
                .state
                .set_workspace_dirs(vec![harness.dir.0.clone()]);
            keyed_plugin(&harness.dir.0);
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            let session = cx
                .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?;
            Ok((session.config_options.unwrap_or_default(),))
        },
    )
    .await;
    assert_eq!(
        names(&opened),
        [
            pair(
                "key:mcp:acp-exa/acp-exa:EXA_KEY",
                "Exa key (acp-exa/acp-exa)"
            ),
            pair(
                "key:mcp:acp-exa/other:OTHER_KEY",
                "Other key (acp-exa/other)"
            ),
        ]
    );
}
