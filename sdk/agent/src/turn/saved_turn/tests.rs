use model::{Message, Part, Role};

use super::*;
use crate::commands::shell::{local_tool_block, ShellRun};
use crate::turn::{ToolStatus, LOCAL_RUN};

fn run(command: &str, status: ToolStatus, output: &str, during_turn: bool) -> ShellRun {
    ShellRun {
        block: local_tool_block(
            LOCAL_RUN,
            serde_json::json!({ "value": command }),
            status,
            output,
            None,
        ),
        during_turn,
        printed: false,
    }
}

fn image() -> Part {
    Part::Image {
        media_type: "image/png".into(),
        data: "AAAA".into(),
    }
}

fn text(content: &str) -> Part {
    Part::Text {
        content: content.into(),
    }
}

/// A saved run reads back as the run it was: its command, whether it
/// failed, its output, whenever it ran and however long its output was.
#[test]
fn a_saved_run_reads_back_from_the_text_it_was_sent_as() {
    for (command, status, output, during) in [
        ("ls", ToolStatus::Done, "a.rs\nb.rs", false),
        ("make", ToolStatus::Error, "exit 2: no rule", true),
        ("true", ToolStatus::Done, "exit 0", false),
        ("echo a\necho b", ToolStatus::Done, "a\nb", false),
        ("true", ToolStatus::Done, "", false),
        (
            "cat README.md",
            ToolStatus::Done,
            "# Title\n```text\nan example\n```\n",
            true,
        ),
        ("echo '```'", ToolStatus::Done, "```", false),
    ] {
        let sent = run(command, status, output, during).for_model(1_000);
        let read = SavedRun::read(&sent).unwrap_or_else(|| panic!("reads: {sent}"));
        assert_eq!(read.command, command);
        assert_eq!(read.failed, status == ToolStatus::Error);
        assert_eq!(read.output, output);
    }
    let cut = run("cat big", ToolStatus::Done, &"x".repeat(500), false).for_model(60);
    let read = SavedRun::read(&cut).expect("a cut output reads");
    assert!(read.output.contains("characters cut"), "{}", read.output);
}

/// Words that look a little like a run are words.
#[test]
fn words_that_only_resemble_a_run_are_not_one() {
    for words in [
        "",
        "The user ran a shell command before this message",
        "The user ran a shell command yesterday; it succeeded.\n$ ls\n```text\nx\n```",
        "The user ran a shell command before this message; it exploded.\n$ ls\n```text\nx\n```",
        "The user ran a shell command before this message; it failed.\n$ ls\nno fence",
        "what does `ls` print?",
    ] {
        assert_eq!(SavedRun::read(words), None, "{words}");
    }
}

/// The block a saved run is shown as is the one the live run ended with
/// (a saved run kept no time, so the live one here took none), under an id
/// of its own.
#[test]
fn a_saved_run_is_shown_as_the_step_it_ended_as() {
    for (command, status, output) in [
        ("make", ToolStatus::Error, "exit 2: no rule"),
        ("ls", ToolStatus::Done, "a.rs"),
    ] {
        let mut live = run(command, status, output, false);
        let saved = SavedRun::read(&live.for_model(1_000)).expect("reads");
        if let crate::turn::Block::ToolCall { call_id, .. } = &mut live.block {
            *call_id = crate::commands::shell::saved_call_id(0);
        }
        assert_eq!(format!("{:?}", saved.block()), format!("{:?}", live.block));
    }
}

/// What a frontend sends is what is read back: the runs a message takes
/// ([`crate::commands::shell::Runs::take_parts`]) go after its words and images, and
/// the message reads as the words typed, the images and each run as it
/// ran, in order.
#[test]
fn the_runs_a_message_took_read_back_apart_from_its_words() {
    let mut runs = crate::commands::shell::Runs::default();
    for (command, status, output) in [
        ("ls", ToolStatus::Done, "a.rs"),
        ("make", ToolStatus::Error, "exit 2: no rule"),
    ] {
        let block = local_tool_block(
            LOCAL_RUN,
            serde_json::json!({ "value": command }),
            status,
            output,
            Some(5),
        );
        let _ = runs.finished(block, false);
    }
    let mut parts = vec![text("what failed?"), image()];
    parts.extend(runs.take_parts(false, 10_000).parts);
    let message = Message::new(Role::User, parts);

    let [turn] = turns(&[message]).try_into().expect("one turn");
    assert_eq!(turn.said, "what failed?");
    assert_eq!(turn.images.len(), 1);
    let read: Vec<_> = turn
        .runs
        .iter()
        .map(|run| (run.command.as_str(), run.failed, run.output.as_str()))
        .collect();
    assert_eq!(
        read,
        [("ls", false, "a.rs"), ("make", true, "exit 2: no rule")]
    );
}

/// The runs are numbered over the whole transcript, so each one's step has
/// an id no other step has: not another saved run's, not a live run's.
#[test]
fn each_saved_run_has_a_step_of_its_own() {
    let ls = text(&run("ls", ToolStatus::Done, "a.rs", false).for_model(1_000));
    let pwd = text(&run("pwd", ToolStatus::Done, "/w", false).for_model(1_000));
    let messages = vec![
        Message::new(Role::User, vec![text("first?"), ls.clone(), pwd]),
        Message::assistant_text("One."),
        Message::new(Role::User, vec![text("second?"), ls]),
        Message::assistant_text("Two."),
    ];
    let ids: Vec<String> = turns(&messages)
        .iter()
        .flat_map(|turn| &turn.runs)
        .map(|run| match run.block() {
            crate::turn::Block::ToolCall { call_id, .. } => call_id,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        ids,
        [
            crate::commands::shell::saved_call_id(1),
            crate::commands::shell::saved_call_id(2),
            crate::commands::shell::saved_call_id(3)
        ]
    );
    assert!(ids
        .iter()
        .all(|id| (1..=3).all(|n| *id != crate::commands::shell::local_call_id(n))));
}

/// A user message is taken apart: the words apart from the images and the
/// runs that went with them, whatever their order.
#[test]
fn a_message_is_the_words_apart_from_what_went_with_them() {
    let ls = run("ls", ToolStatus::Done, "a.rs", false).for_model(1_000);
    let said = said(&[text("what is in src?"), text(&ls), image()]);
    assert_eq!(said.words, "what is in src?");
    assert_eq!(said.images.len(), 1);
    assert_eq!(said.runs.len(), 1);
    assert_eq!(said.runs[0].command, "ls");

    let only = super::said(&[text(&ls), image(), text("then this")]);
    assert_eq!(only.words, "then this");
    assert!(!only.is_empty());
    assert!(super::said(&[text("  ")]).is_empty());
    assert!(!super::said(&[image()]).is_empty());
}

/// A saved `!cmd` is no part of what was said, the answer or the turn
/// count; it goes with the message that carried it.
#[test]
fn a_saved_run_is_not_the_words_of_the_turn_it_went_with() {
    let ls = run("ls", ToolStatus::Done, "a.rs", false).for_model(1_000);
    let messages = vec![
        Message::system("be brief"),
        Message::new(Role::User, vec![text("first?"), image()]),
        Message::assistant_text("One."),
        Message::new(Role::User, vec![text("what is in src?"), text(&ls)]),
        Message::new(
            Role::Assistant,
            vec![Part::ToolCall {
                id: "c1".into(),
                name: "read".into(),
                args: serde_json::json!({}),
            }],
        ),
        Message::new(
            Role::User,
            vec![Part::ToolResult {
                call_id: "c1".into(),
                content: "{}".into(),
            }],
        ),
        Message::assistant_text("A file."),
        Message::assistant_text("Done."),
    ];
    let turns = turns(&messages);
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0].said, "first?");
    assert_eq!(turns[0].images.len(), 1);
    assert!(turns[0].runs.is_empty());
    assert_eq!(turns[0].answer, "One.");
    assert_eq!(turns[0].messages, 1..3);
    assert_eq!(turns[1].said, "what is in src?");
    assert_eq!(turns[1].runs.len(), 1);
    assert_eq!(turns[1].answer, "A file.\n\nDone.");
    assert_eq!(turns[1].messages, 3..8);
}

/// A message of runs alone is still a turn, with no words to say; a blank
/// one and the system's are none.
#[test]
fn a_message_with_nothing_to_show_begins_no_turn() {
    let ls = run("ls", ToolStatus::Done, "a.rs", false).for_model(1_000);
    let messages = vec![
        Message::user("  "),
        Message::assistant_text("stray"),
        Message::new(Role::User, vec![text(&ls)]),
        Message::assistant_text("ok"),
    ];
    let turns = turns(&messages);
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].said, "");
    assert_eq!(turns[0].runs.len(), 1);
    assert_eq!(turns[0].answer, "ok");
}

/// Two runs saved into one message, read back the way a frontend replays
/// them (the trace told, then the step pushed after the turn before), are
/// two nodes of that turn, each opening its own step.
#[test]
fn two_runs_read_back_into_one_turn_are_two_steps() {
    use crate::turn::trace::{NodeKind, StepRef};
    use crate::turn::Transcript;

    let ls = text(&run("ls", ToolStatus::Done, "a.rs", false).for_model(1_000));
    let pwd = text(&run("pwd", ToolStatus::Done, "/w", false).for_model(1_000));
    let messages = vec![
        Message::user("first?"),
        Message::assistant_text("One."),
        Message::new(Role::User, vec![text("second?"), ls, pwd]),
        Message::assistant_text("Two."),
    ];
    let mut transcript = Transcript::new();
    for turn in turns(&messages) {
        for run in &turn.runs {
            let block = run.block();
            transcript.ran_locally(&block);
            transcript.push(block);
        }
        transcript.replay_saved(turn.said, turn.answer);
    }
    let trace = transcript.trace();
    let steps: Vec<Option<StepRef>> = trace.turns[0]
        .nodes
        .iter()
        .filter(|node| matches!(&node.kind, NodeKind::Tool(call) if call.yours))
        .map(|node| node.step.clone())
        .collect();
    assert_eq!(steps.len(), 2, "{steps:?}");
    assert!(steps.iter().all(Option::is_some), "{steps:?}");
    assert_ne!(steps[0], steps[1], "each run opens its own step");
}
