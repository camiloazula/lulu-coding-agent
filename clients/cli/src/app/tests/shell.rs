//! What is the terminal's: where a run's row is printed, and when. The rules
//! of the runs (saved, skipped, the parts they become) are tested in
//! `agent::shell`.

use std::sync::Arc;

use serde_json::json;

use crate::app::App;
use crate::turn::{local_tool_block, step::LOCAL_RUN, ToolStatus, TurnBlock};

fn app() -> App {
    App::new(
        Some(agent::ModelRef::new(agent::ProviderName::openai(), "m")),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        Vec::new(),
    )
}

/// The step block a `!cmd` run ends with.
fn run(command: &str, status: ToolStatus, output: &str) -> TurnBlock {
    local_tool_block(
        LOCAL_RUN,
        json!({ "value": command }),
        status,
        output,
        Some(5),
    )
}

/// The commands of the `!cmd` rows printed so far.
fn printed_runs(app: &App) -> Vec<String> {
    app.conversation
        .transcript
        .pending_blocks
        .iter()
        .filter_map(|block| match block {
            TurnBlock::ToolCall { args, .. } => args
                .get("value")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string),
            _ => None,
        })
        .collect()
}

/// Between turns a run's row is printed at once, and once; a skip prints its
/// notice after it.
#[test]
fn a_run_between_turns_is_printed_at_once_and_a_skip_says_so() {
    let mut app = app();
    app.shell_run_finished(run("env", ToolStatus::Done, "TOKEN=x"));
    assert_eq!(printed_runs(&app), ["env"]);
    app.save_shell_runs();
    assert_eq!(printed_runs(&app), ["env"], "printed once");
    app.shell_run_finished(run("ls", ToolStatus::Done, "a.rs"));
    app.skip_shell_runs();
    assert!(matches!(
        app.conversation.transcript.pending_blocks.last(),
        Some(TurnBlock::System { text }) if text == "!ls skipped, not saved into the conversation"
    ));
}

/// During a turn a run waits in the card, never printed between the agent's
/// steps; saved, it is printed when the stream ends, after the turn's rows.
#[test]
fn a_run_during_a_turn_is_printed_when_the_stream_ends() {
    let mut app = app();
    app.start_stream();
    app.shell_run_finished(run("cargo test", ToolStatus::Error, "exit 101: 1 failed"));
    assert!(
        printed_runs(&app).is_empty(),
        "not between the agent's steps"
    );
    app.save_shell_runs();
    assert!(printed_runs(&app).is_empty(), "the turn still runs");

    app.conversation
        .transcript
        .pending_blocks
        .push(TurnBlock::Text {
            text: "the turn's answer".into(),
        });
    app.finish_stream();
    assert_eq!(printed_runs(&app), ["cargo test"]);
    assert!(matches!(
        app.conversation.transcript.pending_blocks.last(),
        Some(TurnBlock::ToolCall { .. })
    ));
}

/// Skipped during a turn, a run leaves nothing behind in the scrollback.
#[test]
fn a_run_skipped_during_a_turn_prints_nothing() {
    let mut app = app();
    app.start_stream();
    app.shell_run_finished(run("env", ToolStatus::Done, "TOKEN=x"));
    app.skip_shell_runs();
    app.finish_stream();
    assert!(app.conversation.transcript.pending_blocks.is_empty());
}

/// A message sent takes the runs with it and prints the one still waiting
/// above itself; `/clear` drops what was asking or saved.
#[test]
fn sending_prints_a_waiting_run_and_a_cleared_conversation_drops_its_runs() {
    let mut app = app();
    app.shell_run_finished(run("pwd", ToolStatus::Done, "/work"));
    assert_eq!(app.take_shell_parts().len(), 1);
    assert!(!app.shell.is_asking());

    app.shell_run_finished(run("ls", ToolStatus::Done, "a.rs"));
    app.save_shell_runs();
    app.shell_run_finished(run("date", ToolStatus::Done, "today"));
    app.clear_conversation_view();
    assert!(!app.shell.is_asking());
    assert!(app.take_shell_parts().is_empty());
}

/// A load of another session leaves the conversation as `/clear` does: the
/// runs asking or saved for it are dropped, not sent under the session
/// loaded.
#[test]
fn a_forgotten_conversation_drops_its_runs() {
    let mut app = app();
    app.shell_run_finished(run("ls", ToolStatus::Done, "a.rs"));
    app.save_shell_runs();
    app.shell_run_finished(run("date", ToolStatus::Done, "today"));
    assert!(app.shell.is_asking());
    app.forget_conversation();
    assert!(!app.shell.is_asking());
    assert!(app.take_shell_parts().is_empty());
}
