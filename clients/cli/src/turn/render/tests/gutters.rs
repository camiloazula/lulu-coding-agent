//! Turn render tests of the shared gutter, scrubbed controls, problem states, rejected drafts.

use super::*;

fn incomplete(recovery_spent: bool) -> TurnBlock {
    TurnBlock::Incomplete {
        ending: agent::TurnIncomplete {
            reason: agent::IncompleteReason::Stalled,
            promised: "Let me read:".to_string(),
            recovery_spent,
        },
    }
}

#[test]
fn finalized_turn_blocks_share_left_gutter() {
    let blocks = [
        TurnBlock::UserBar {
            text: "a question\nover two lines".into(),
            verb_len: None,
        },
        TurnBlock::Thinking {
            text: "reasoning".into(),
            elapsed_ms: Some(1_000),
        },
        TurnBlock::Text {
            text: "assistant reply".into(),
        },
        rejected_draft(),
        TurnBlock::ToolCall {
            label: crate::registration::label_of(
                "read",
                &serde_json::json!({ "path": "Cargo.toml" }),
            ),
            call_id: "call-1".into(),
            name: "read".into(),
            args: serde_json::json!({ "path": "Cargo.toml" }),
            status: ToolStatus::Done,
            result: None,
            progress: agent::turn::Progress::default(),
            elapsed_ms: Some(12),
        },
        TurnBlock::Stats {
            in_tok: 12,
            out_tok: 34,
            elapsed_ms: 1_200,
            work: agent::turn::Tally::default(),
        },
        TurnBlock::Cancelled { elapsed_ms: 900 },
        incomplete(false),
        TurnBlock::Failed {
            failure: crate::turn::Failure::Run,
            message: "model: request: connection refused".into(),
        },
        TurnBlock::Error {
            text: "Error: failed".into(),
        },
    ];

    for block in blocks {
        for line in block_to_lines(&block, 80)
            .into_iter()
            .filter(|line| !line.spans.is_empty())
        {
            let rendered: String = line
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect();
            assert!(rendered.starts_with("  "), "{block:?}: {rendered:?}");
        }
    }
}

#[test]
fn every_block_kind_is_scrubbed_of_terminal_controls() {
    let hostile = "safe\x1b]0;x\x07\x1b[2J\u{202e}\u{200b}\u{9b}text";
    let tool_result =
        serde_json::json!({ "code": "error", "summary": hostile, "error": hostile }).to_string();
    let tool = TurnBlock::ToolCall {
        label: crate::registration::label_of("bash", &serde_json::json!({ "command": hostile })),
        call_id: "c".to_string(),
        name: "bash".to_string(),
        args: serde_json::json!({ "command": hostile }),
        status: ToolStatus::Error,
        result: Some(tool_result),
        progress: agent::turn::Progress::default(),
        elapsed_ms: Some(5),
    };
    let read = TurnBlock::ToolCall {
        label: crate::registration::label_of("read", &serde_json::json!({ "path": hostile })),
        call_id: "r".to_string(),
        name: "read".to_string(),
        args: serde_json::json!({ "path": hostile }),
        status: ToolStatus::Done,
        result: None,
        progress: agent::turn::Progress::default(),
        elapsed_ms: Some(5),
    };
    let blocks = vec![
        TurnBlock::UserBar {
            text: hostile.to_string(),
            verb_len: None,
        },
        TurnBlock::Thinking {
            text: hostile.to_string(),
            elapsed_ms: Some(10),
        },
        TurnBlock::Text {
            text: hostile.to_string(),
        },
        TurnBlock::RejectedDraft {
            text: hostile.to_string(),
            capability: hostile.to_string(),
            reason: hostile.to_string(),
            continues: false,
        },
        tool,
        TurnBlock::Steps {
            steps: vec![read.clone(), read.clone(), read],
        },
        TurnBlock::System {
            text: hostile.to_string(),
        },
        TurnBlock::Incomplete {
            ending: agent::TurnIncomplete {
                reason: agent::IncompleteReason::Stalled,
                promised: hostile.to_string(),
                recovery_spent: false,
            },
        },
        TurnBlock::Failed {
            failure: crate::turn::Failure::Run,
            message: hostile.to_string(),
        },
        TurnBlock::Error {
            text: hostile.to_string(),
        },
    ];
    for block in &blocks {
        // The detail view's row and content too (§9.15): the reasoning and
        // the draft reach the screen only there.
        let detail = [crate::turn::detail::row(block, 80)];
        for line in block_to_lines(block, 80)
            .iter()
            .chain(active_block_to_lines(block, 80).iter())
            .chain(detail.iter())
            .chain(crate::turn::detail::body(block, 80, None).iter())
        {
            let text = line_text(line);
            assert!(
                !text.chars().any(crate::sanitize::is_hostile),
                "{block:?}: {text:?}"
            );
        }
    }
    let rendered = block_to_lines(&blocks[2], 80)
        .iter()
        .map(line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(rendered.contains("safe]0;x[2Jtext"), "{rendered:?}");
}

/// §9.10: `▲ Stopped before finishing` in `warn`, bold; the cause in
/// `muted` under it; then the keys that fix it.
#[test]
fn an_incomplete_turn_is_a_problem_state_with_its_keys() {
    let lines = block_to_lines(&incomplete(false), 120);
    let rows: Vec<String> = lines.iter().map(line_text).collect();
    assert_eq!(
        rows,
        [
            "  ▲ Stopped before finishing",
            "    It said \"Let me read:\" but made no tool call.",
            "    enter resume  ·  /retry start over  ·  /model try another model",
        ]
    );
    let title = Style::default()
        .fg(theme().warn)
        .add_modifier(Modifier::BOLD);
    assert_eq!(lines[0].spans[1].style, title);
    assert_eq!(lines[0].spans[2].style, title);
    assert_eq!(lines[1].spans[1].style.fg, Some(theme().muted));
    let keys = &lines[2].spans;
    assert_eq!(keys[1].content, "enter");
    assert_eq!(keys[1].style.fg, Some(theme().text));
    assert!(keys[1].style.add_modifier.contains(Modifier::BOLD));
    assert_eq!(keys[3].style.fg, Some(theme().hint));
    assert_eq!(keys[5].content, "/retry");
    assert!(keys[5].style.add_modifier.contains(Modifier::BOLD));

    let again: Vec<String> = block_to_lines(&incomplete(true), 120)
        .iter()
        .map(line_text)
        .collect();
    assert_eq!(again[0], "  ▲ Stopped again before finishing");
    assert_eq!(
        again[2], "    /retry start over  ·  /model try another model",
        "a second strike does not resume"
    );
}

/// §9.10's error: `✗` and a title in `err`, bold, the error as its cause,
/// and `enter try again · /model change provider`.
#[test]
fn a_failed_turn_is_a_problem_state_with_its_keys() {
    let lines = block_to_lines(
        &TurnBlock::Failed {
            failure: crate::turn::Failure::Run,
            message: "model: request: error sending request for url (http://localhost:8000)".into(),
        },
        120,
    );
    let rows: Vec<String> = lines.iter().map(line_text).collect();
    assert_eq!(
        rows,
        [
            "  ✗ The turn failed",
            "    Model: request: error sending request for url (http://localhost:8000).",
            "    enter try again  ·  /model change provider",
        ]
    );
    assert_eq!(lines[0].spans[2].style.fg, Some(theme().err));
    assert!(lines[0].spans[2]
        .style
        .add_modifier
        .contains(Modifier::BOLD));
    let session: Vec<String> = block_to_lines(
        &TurnBlock::Failed {
            failure: crate::turn::Failure::Session,
            message: "failed to load the conversation: gone".into(),
        },
        120,
    )
    .iter()
    .map(line_text)
    .collect();
    assert_eq!(
        session,
        [
            "  ✗ Lulu could not run the turn",
            "    Failed to load the conversation: gone.",
            "    /model change provider",
        ],
        "running it again would fail the same way, so no enter"
    );
}

fn rejected_draft() -> TurnBlock {
    TurnBlock::RejectedDraft {
        text: "There are 12.\n\nAll in src.".to_string(),
        capability: "grounding".to_string(),
        reason: "\nthe count 12 is not supported\nquote the search".to_string(),
        continues: false,
    }
}

#[test]
fn a_collapsed_rejected_draft_is_one_dim_row_naming_the_capability() {
    let lines = block_to_lines(&rejected_draft(), 80);
    assert_eq!(lines.len(), 1, "{lines:?}");
    let row = &lines[0];
    assert_eq!(
        line_text(row),
        "  ↻ Draft rejected by grounding: the count 12 is not supported  ▸"
    );
    assert_eq!(
        row.spans[1].style.fg,
        Some(theme().hint),
        "the retried glyph is hint, like its row"
    );
    assert_eq!(row.spans[2].style.fg, Some(theme().hint));
    assert!(
        !row.spans[2].style.add_modifier.contains(Modifier::ITALIC),
        "§4: italic is for comments and locked only"
    );

    let narrow = block_to_lines(&rejected_draft(), 30);
    assert!(
        crate::ui_text::line_width(&narrow[0]) <= 30 - RIGHT_MARGIN as usize,
        "a long reason is cut to the row: {:?}",
        line_text(&narrow[0])
    );
    assert!(line_text(&narrow[0]).contains('…'));
}

/// The draft opens in the detail view (§9.15), under its row with `▾`: the
/// whole reason in `muted`, then the draft as it streamed.
#[test]
fn the_detail_view_shows_a_rejected_draft_under_its_row() {
    let draft = rejected_draft();
    let row = line_text(&crate::turn::detail::row(&draft, 80));
    assert!(row.ends_with('▾'), "{row:?}");
    let body = crate::turn::detail::body(&draft, 80, None);
    let texts: Vec<String> = body.iter().map(line_text).collect();
    assert_eq!(
        texts,
        [
            "  the count 12 is not supported",
            "  quote the search",
            "",
            "  There are 12.",
            "",
            "  All in src."
        ]
    );
    assert_eq!(body[0].spans[1].style.fg, Some(theme().muted));
}
