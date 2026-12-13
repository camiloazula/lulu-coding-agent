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

mod asides;
mod cancel;
mod command_output;
mod commands;
mod compaction;
mod drafts;
mod load;
mod options;
mod permission;
mod plugin_keys;
mod retry;
mod sessions;
mod settings;
mod settle;
mod steps;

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

/// The current value of option `id` in `options`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn option_value(options: &[SessionConfigOption], id: &str) -> serde_json::Value {
    let option = options
        .iter()
        .find(|o| o.id.0.as_ref() == id)
        .unwrap_or_else(|| panic!("{id} option"));
    serde_json::to_value(option).unwrap()["currentValue"].clone()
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

/// The text of the agent messages a scenario received, joined.
fn all_agent_text(client: &ClientSide) -> String {
    agent_messages(client).join("\n")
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

/// The `OpenAI` protocol's levels, declared by the test providers: lulu offers
/// and sends an effort only for levels it can back (#356).
fn openai_levels() -> Vec<String> {
    agent::providers::effort_level_names(agent::BackendProtocol::OpenAi)
        .into_iter()
        .map(String::from)
        .collect()
}
