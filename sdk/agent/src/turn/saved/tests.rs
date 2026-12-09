use model::{Message, Part, Role};

use super::*;
use crate::shell::{local_tool_block, Run};
use crate::turn::{ToolStatus, LOCAL_RUN};

fn run(command: &str, status: ToolStatus, output: &str, during_turn: bool) -> Run {
    Run {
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
/// (a saved run kept no time, so the live one here took none).
#[test]
fn a_saved_run_is_shown_as_the_step_it_ended_as() {
    for (command, status, output) in [
        ("make", ToolStatus::Error, "exit 2: no rule"),
        ("ls", ToolStatus::Done, "a.rs"),
    ] {
        let live = run(command, status, output, false);
        let saved = SavedRun::read(&live.for_model(1_000)).expect("reads");
        assert_eq!(format!("{:?}", saved.block()), format!("{:?}", live.block));
    }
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
