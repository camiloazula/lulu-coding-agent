use std::sync::Arc;

use agent::Part;
use serde_json::json;

use super::{skipped, ShellRun};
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
fn run(cmd: &str, status: ToolStatus, output: &str) -> TurnBlock {
    local_tool_block(LOCAL_RUN, json!({ "value": cmd }), status, output, Some(5))
}

/// The texts of the parts a sent message carries.
fn texts(parts: &[Part]) -> Vec<String> {
    parts
        .iter()
        .map(|part| match part {
            Part::Text { content } => content.to_string(),
            other => format!("{other:?}"),
        })
        .collect()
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

/// Between turns a run is printed at once and asks; `enter` saves it, and
/// it goes with the next message: the command, that it succeeded, and its
/// output. The card is gone.
#[test]
fn a_run_between_turns_is_printed_then_saved_with_the_next_message() {
    let mut app = app();
    app.shell_run_finished(run("ls", ToolStatus::Done, "a.rs\nb.rs"));
    assert_eq!(printed_runs(&app), ["ls"]);
    assert!(app.shell.is_asking());

    app.save_shell_runs();
    assert!(!app.shell.is_asking());
    assert_eq!(printed_runs(&app), ["ls"], "printed once");
    let parts = texts(&app.take_shell_parts());
    assert_eq!(parts.len(), 1);
    assert!(
        parts[0].contains("before this message; it succeeded."),
        "{}",
        parts[0]
    );
    assert!(
        parts[0].contains("$ ls\n```text\na.rs\nb.rs\n```"),
        "{}",
        parts[0]
    );
    assert!(app.take_shell_parts().is_empty(), "sent once");
}

/// `esc` leaves a printed run out: a notice says so, and nothing goes with
/// the next message.
#[test]
fn a_run_skipped_says_so_and_is_never_sent() {
    let mut app = app();
    app.shell_run_finished(run("env", ToolStatus::Done, "TOKEN=x"));
    app.skip_shell_runs();
    assert!(!app.shell.is_asking());
    assert!(matches!(
        app.conversation.transcript.pending_blocks.last(),
        Some(TurnBlock::System { text }) if *text == skipped("env")
    ));
    assert!(app.take_shell_parts().is_empty());
}

/// During a turn a run waits in the card, never printed between the
/// agent's steps. Saved, it is printed when the turn ends, after the turn's
/// rows, and the model is told it may show files as they were.
#[test]
fn a_run_during_a_turn_waits_and_is_printed_when_the_turn_ends() {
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
    let parts = texts(&app.take_shell_parts());
    assert!(
        parts[0].contains("while you were working on the last turn")
            && parts[0].contains("it failed")
            && parts[0].contains("exit 101: 1 failed"),
        "{}",
        parts[0]
    );
}

/// Skipped during a turn, a run leaves nothing behind.
#[test]
fn a_run_skipped_during_a_turn_leaves_nothing() {
    let mut app = app();
    app.start_stream();
    app.shell_run_finished(run("env", ToolStatus::Done, "TOKEN=x"));
    app.skip_shell_runs();
    app.finish_stream();
    assert!(app.conversation.transcript.pending_blocks.is_empty());
    assert!(app.take_shell_parts().is_empty());
}

/// Sending is saving: a message sent with the card up takes its runs, in
/// the order they ran.
#[test]
fn sending_saves_every_run_asking_in_order() {
    let mut app = app();
    app.shell_run_finished(run("pwd", ToolStatus::Done, "/work"));
    app.save_shell_runs();
    app.shell_run_finished(run("git status", ToolStatus::Done, "clean"));
    let parts = texts(&app.take_shell_parts());
    assert_eq!(parts.len(), 2);
    assert!(parts[0].contains("$ pwd") && parts[1].contains("$ git status"));
    assert!(!app.shell.is_asking());
}

/// A long output keeps its head and its tail within the tool-output budget
/// of the window, and says how much was cut.
#[test]
fn a_long_output_is_cut_to_the_budget_head_and_tail() {
    let output = (0..5_000)
        .map(|n| format!("line {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    let run = ShellRun {
        block: run("seq", ToolStatus::Done, output.trim_end()),
        during_turn: false,
        printed: true,
    };
    let text = run.for_model(1_000);
    assert!(text.contains("line 0\n"), "the head stays");
    assert!(text.contains("line 4999"), "the tail stays");
    assert!(text.contains("characters cut …]"), "the cut is named");
    assert!(text.len() < 1_400, "{}", text.len());
}

/// `/clear` drops the runs asking and the ones saved: they belonged to the
/// conversation it left.
#[test]
fn a_cleared_conversation_drops_its_runs() {
    let mut app = app();
    app.shell_run_finished(run("ls", ToolStatus::Done, "a.rs"));
    app.save_shell_runs();
    app.shell_run_finished(run("pwd", ToolStatus::Done, "/work"));
    app.clear_conversation_view();
    assert!(!app.shell.is_asking());
    assert!(app.take_shell_parts().is_empty());
}
