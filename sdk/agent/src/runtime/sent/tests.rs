use std::sync::Arc;

use capabilities_core::RequestEdit;
use model::{CompletionRequest, Message, Part, ToolChoice, ToolDef};

use super::*;

fn edit_of<'a>(
    messages: &'a mut Vec<Message>,
    suffix: &'a mut String,
    tools: &'a mut Vec<ToolDef>,
) -> RequestEdit<'a> {
    RequestEdit {
        messages,
        system_suffix: suffix,
        tool_defs: tools,
    }
}

/// What each capability added is its own, whether it used the edit's
/// methods or wrote the suffix itself; the blank line that joins two blocks
/// is not part of either.
#[test]
fn what_grew_while_a_capability_ran_is_its_own() {
    let mut messages = vec![Message::system("sys"), Message::user("hi")];
    let (mut suffix, mut tools) = (String::new(), Vec::new());
    let mut added = Added::default();
    let mut edit = edit_of(&mut messages, &mut suffix, &mut tools);

    let before = Mark::of(&edit);
    edit.append_system_context("# Workspace\n- Today's date: 2026-11-30");
    edit.append_tail_context("Files you read this turn: a.rs");
    added.note("workspace-context", &before, &edit);

    let before = Mark::of(&edit);
    // As the tool-search capability writes its note: by hand.
    edit.system_suffix.push_str("\n\nMore tools can be loaded.");
    added.note("tool-search", &before, &edit);

    let before = Mark::of(&edit);
    added.note("quiet", &before, &edit);

    let before = Mark::of(&edit);
    edit.append_tail_context("# Outputs saved to files");
    added.note("memory", &before, &edit);

    assert_eq!(
        added.system,
        [
            (
                Source::Capability("workspace-context".into()),
                "# Workspace\n- Today's date: 2026-11-30".into()
            ),
            (
                Source::Capability("tool-search".into()),
                "More tools can be loaded.".into()
            ),
        ]
    );
    assert_eq!(
        added.tail,
        [
            (
                Source::Capability("workspace-context".into()),
                "Files you read this turn: a.rs".into()
            ),
            (
                Source::Capability("memory".into()),
                "# Outputs saved to files".into()
            ),
        ]
    );
}

/// A request whose last message is not the user's gets the context as a
/// message of its own; it is found there too.
#[test]
fn the_tail_is_found_in_a_message_of_its_own() {
    let mut messages = vec![Message::system("sys"), Message::assistant_text("done")];
    let (mut suffix, mut tools) = (String::new(), Vec::new());
    let mut added = Added::default();
    let mut edit = edit_of(&mut messages, &mut suffix, &mut tools);
    let before = Mark::of(&edit);
    edit.append_tail_context("# Current task state");
    added.note("memory", &before, &edit);
    assert_eq!(
        added.tail,
        [(
            Source::Capability("memory".into()),
            "# Current task state".into()
        )]
    );
}

fn request(tools: &[(&str, &str)]) -> CompletionRequest {
    CompletionRequest {
        messages: Vec::new(),
        tools: tools
            .iter()
            .map(|(name, description)| {
                ToolDef::new(*name, *description, serde_json::json!({"type": "object"}))
            })
            .collect(),
        reasoning: None,
        max_tokens: Some(4_096),
        tool_choice: ToolChoice::Auto,
    }
}

fn parts(system: &str, blocks: &[(&str, &str)], tail: &[(&str, &str)]) -> Parts {
    let pieces = |list: &[(&str, &str)]| {
        list.iter()
            .map(|(name, text)| (Source::Capability((*name).into()), Arc::from(*text)))
            .collect()
    };
    Parts {
        system: Arc::from(system),
        blocks: pieces(blocks),
        tail: pieces(tail),
    }
}

/// Each kind of change is seen, and nothing else: a text rides with the
/// request's start only when the session had not sent its version before.
#[test]
fn a_text_rides_only_when_its_version_is_new_to_the_session() {
    let mut last = LastSent::default();
    let first = last.sent(
        &parts(
            "sys",
            &[("workspace-context", "date 1")],
            &[("memory", "recall 1")],
        ),
        &request(&[("read", "Read a file")]),
    );
    assert!(first.system.text.is_some(), "the first request carries all");
    assert!(first.blocks[0].text.is_some());
    assert!(first.tools[0].tool.is_some());
    assert!(first.tail[0].text.is_some());

    // The same again: every version, no text.
    let same = last.sent(
        &parts(
            "sys",
            &[("workspace-context", "date 1")],
            &[("memory", "recall 1")],
        ),
        &request(&[("read", "Read a file")]),
    );
    assert_eq!(same.system.version, first.system.version);
    assert!(same.system.text.is_none());
    assert!(same.blocks[0].text.is_none());
    assert!(same.tools[0].tool.is_none());
    assert!(same.tail[0].text.is_none());
    assert_eq!(same.system.bytes, 3, "the size rides always");

    // The tail changes; only it rides.
    let tail = last.sent(
        &parts(
            "sys",
            &[("workspace-context", "date 1")],
            &[("memory", "recall 2")],
        ),
        &request(&[("read", "Read a file")]),
    );
    assert!(tail.system.text.is_none() && tail.blocks[0].text.is_none());
    assert_eq!(tail.tail[0].text.as_deref(), Some("recall 2"));

    // A block, a tool's description and the system prompt change, each
    // alone carried; a tool added rides, the one kept does not.
    let block = last.sent(
        &parts(
            "sys",
            &[("workspace-context", "date 2")],
            &[("memory", "recall 2")],
        ),
        &request(&[("read", "Read a file")]),
    );
    assert_eq!(block.blocks[0].text.as_deref(), Some("date 2"));
    assert!(block.system.text.is_none() && block.tail[0].text.is_none());
    let tool = last.sent(
        &parts(
            "sys",
            &[("workspace-context", "date 2")],
            &[("memory", "recall 2")],
        ),
        &request(&[("read", "Read a UTF-8 file"), ("edit", "Change a file")]),
    );
    assert!(tool.tools.iter().all(|tool| tool.tool.is_some()));
    assert!(tool.system.text.is_none() && tool.blocks[0].text.is_none());
    let system = last.sent(
        &parts(
            "sys 2",
            &[("workspace-context", "date 2")],
            &[("memory", "recall 2")],
        ),
        &request(&[("read", "Read a UTF-8 file"), ("edit", "Change a file")]),
    );
    assert_eq!(system.system.text.as_deref(), Some("sys 2"));
    assert!(system.tools.iter().all(|tool| tool.tool.is_none()));
    assert_eq!(system.max_tokens, Some(4_096));
}

/// The work ledger leads the end, before the revert note and what the
/// capabilities added; a block a hook took back out of the request is not
/// recorded, and with nothing redacted each piece is as it was built.
#[test]
fn the_ledger_leads_and_only_what_is_sent_is_kept() {
    let messages = vec![
        Message::system("sys\n\n# Workspace"),
        Message::user("go\n\nContext for this request:\n\nnote\n\nrecall"),
    ];
    let mut added = Added::default();
    added.system.push((
        Source::Capability("workspace-context".into()),
        "# Workspace".into(),
    ));
    added
        .system
        .push((Source::Capability("gone".into()), "taken out".into()));
    added.tail_from(Source::RevertNote, "note");
    added
        .tail
        .push((Source::Capability("memory".into()), "recall".into()));
    added.ledger(Some("Done so far: go"));
    let mut sent = messages;
    if let Some(Part::Text { content }) = sent[1].parts.first_mut() {
        *content = format!("{content}\n\nDone so far: go").into();
    }
    let before = Unscrubbed::of(&sent);
    let parts = Parts::of("sys", added, &before, &sent);
    assert_eq!(parts.system.as_ref(), "sys");
    assert_eq!(
        parts.blocks,
        [(
            Source::Capability("workspace-context".into()),
            Arc::from("# Workspace")
        )]
    );
    let sources: Vec<&Source> = parts.tail.iter().map(|(source, _)| source).collect();
    assert_eq!(
        sources,
        [
            &Source::WorkLedger,
            &Source::RevertNote,
            &Source::Capability("memory".into())
        ]
    );
}
