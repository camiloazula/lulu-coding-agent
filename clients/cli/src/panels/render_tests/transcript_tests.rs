//! The transcript as the `working`, `done` and `states` mockups draw it
//! (design spec §9.4–§9.6, §9.9, §9.10): what a flush prints into scrollback,
//! row for row, blank rows included, and the live area under it.

use std::time::{Duration, Instant};

use agent::{AgentErrorSource, IncompleteReason, TurnIncomplete};
use ratatui::style::Modifier;

use crate::theme::theme;

use super::*;
use crate::turn::{ToolStatus, TurnBlock};

/// The mockups' terminal: 1040px of 14px monospace.
const WIDTH: u16 = 120;

/// The rows one flush pushes into scrollback, as the terminal gets them.
fn printed(app: &mut crate::app::App) -> Vec<String> {
    let lines = crate::scrollback::pending_lines(app, WIDTH as usize);
    crate::scrollback::wrap_rows(lines, WIDTH)
        .iter()
        .map(|line| line_text(line).trim_end().to_string())
        .collect()
}

fn step(name: &str, args: serde_json::Value, result: Option<&str>, ms: u64) -> TurnBlock {
    TurnBlock::ToolCall {
        call_id: String::new(),
        name: name.to_string(),
        args,
        status: ToolStatus::Done,
        result: result.map(ToString::to_string),
        elapsed_ms: Some(ms),
    }
}

fn read(path: &str, lines: u64, ms: u64) -> TurnBlock {
    let result = serde_json::json!({ "code": "ok", "summary": "", "data": { "lines": lines } });
    step(
        "read",
        serde_json::json!({ "path": path }),
        Some(&result.to_string()),
        ms,
    )
}

/// `  ✓ Read    path` … `meta`, the meta's last cell two before the edge.
fn step_row(start: &str, meta: &str) -> String {
    let pad = WIDTH as usize - 2 - crate::ui_text::display_width(start) - meta.chars().count();
    format!("{start}{}{meta}", " ".repeat(pad))
}

fn message(text: &str) -> TurnBlock {
    TurnBlock::UserBar {
        text: text.to_string(),
    }
}

/// The working mockup: your message in full, the thought, the steps with
/// three reads folded, the answer so far, and the step running now over the
/// live line.
#[test]
fn the_transcript_matches_the_working_mockup() {
    let mut app = status_app();
    app.start_stream();
    app.conversation.pending_blocks = vec![
        message(
            "Add a --json flag to the status command. Keep the table as the\n\
             default output, and cover it with a test.",
        ),
        TurnBlock::Thinking {
            text: "The table printer is called unconditionally.".to_string(),
            elapsed_ms: Some(3_000),
            expanded: false,
        },
        read("clients/cli/src/slash/status.rs", 112, 12),
        step(
            "text_search",
            serde_json::json!({ "pattern": "print_table", "path": "clients/" }),
            Some(r#"{"code":"ok","summary":"","data":{"count":4,"truncated":false}}"#),
            8,
        ),
        read("clients/cli/src/slash/mod.rs", 40, 10),
        read("clients/cli/src/main.rs", 900, 11),
        read("clients/cli/src/app/mod.rs", 380, 10),
        TurnBlock::Text {
            text: "`run` always calls `print_table`, so I'll branch on a new `json` flag."
                .to_string(),
        },
    ];
    assert_eq!(
        printed(&mut app),
        [
            "  ▌ Add a --json flag to the status command. Keep the table as the",
            "  ▌ default output, and cover it with a test.",
            "",
            "  ◇ Thought for 3s  ▸",
            "",
            &step_row(
                "  ✓ Read    clients/cli/src/slash/status.rs",
                "112 lines · 12ms"
            ),
            &step_row("  ✓ Search  \"print_table\" in clients/", "4 matches · 8ms"),
            &step_row("  ✓ Read    3 files  ▸", "31ms"),
            "",
            "  run always calls print_table, so I'll branch on a new json flag.",
        ]
    );

    // The step running now, over the live line.
    app.conversation.active_block = Some(TurnBlock::ToolCall {
        call_id: "run".to_string(),
        name: "bash".to_string(),
        args: serde_json::json!({ "command": "cargo test -p lulu status" }),
        status: ToolStatus::Running,
        result: None,
        elapsed_ms: None,
    });
    app.turn.tool_started_at = Instant::now().checked_sub(Duration::from_millis(4_200));
    app.turn.stream_start = Instant::now().checked_sub(Duration::from_secs(14));
    app.turn.stream_out_tokens = 3_100;
    set_input(&mut app, "also mention it in --help");
    let rows = draw_live_area(&mut app, WIDTH);
    let run = step_row("  ⠋ Run     cargo test -p lulu status", "running 4s");
    let at = rows
        .iter()
        .position(|row| *row == run)
        .unwrap_or_else(|| panic!("{rows:#?}"));
    assert_eq!(rows[at + 1], "  ⠋ Working  14s · 3.1k tokens · esc stop");
    assert!(
        rows.iter()
            .any(|row| row.starts_with("  enter queue for after this turn")),
        "{rows:#?}"
    );
}

/// The done mockup: a finished run, the answer, the turn footer in `hint`,
/// then your follow-up, one blank row between blocks.
#[test]
fn the_transcript_matches_the_done_mockup() {
    let mut app = status_app();
    app.start_stream();
    app.conversation.pending_blocks = vec![
        step(
            "bash",
            serde_json::json!({ "command": "cargo test -p lulu status" }),
            Some(r#"{"code":"ok","summary":"exit=0","data":{"exit":0,"output":"ok"}}"#),
            6_200,
        ),
        TurnBlock::Text {
            text: "**Done.** `lulu status --json` prints the report as JSON; the table stays \
                   the default."
                .to_string(),
        },
        TurnBlock::Stats {
            in_tok: 1_800,
            out_tok: 312,
            elapsed_ms: 5_400,
        },
        message("also mention it in --help"),
        TurnBlock::Text {
            text: "Added a line for `--json` to `lulu status --help`.".to_string(),
        },
        TurnBlock::Stats {
            in_tok: 2_000,
            out_tok: 64,
            elapsed_ms: 1_100,
        },
    ];
    app.finish_stream();
    let lines = crate::scrollback::pending_lines(&mut app, WIDTH as usize);
    let rows: Vec<String> = crate::scrollback::wrap_rows(lines.clone(), WIDTH)
        .iter()
        .map(|line| line_text(line).trim_end().to_string())
        .collect();
    assert_eq!(
        rows,
        [
            &step_row("  ✓ Run     cargo test -p lulu status", "6.2s"),
            "",
            "  Done. lulu status --json prints the report as JSON; the table stays the default.",
            "",
            "  5.4s · 1.8k in · 312 out",
            "",
            "  ▌ also mention it in --help",
            "",
            "  Added a line for --json to lulu status --help.",
            "",
            "  1.1s · 2k in · 64 out",
        ]
    );
    let footer = lines
        .iter()
        .find(|line| line_text(line).contains("312 out"))
        .unwrap();
    assert!(footer
        .spans
        .iter()
        .all(|span| span.style.fg == Some(theme().hint)));
    let message = lines
        .iter()
        .find(|line| line_text(line).contains("also mention"))
        .unwrap();
    assert_eq!(message.spans[1].style.fg, Some(theme().accent));
}

/// The states mockup: a rejected draft beside the step before it, the three
/// problem shapes with their keys, the stop, and notices, each problem a
/// block of its own.
#[test]
fn the_transcript_matches_the_states_mockup() {
    let mut app = status_app();
    app.conversation.pending_blocks = vec![
        message("What if acp needs to search the web?"),
        read("clients/acp/Cargo.toml", 31, 9),
        TurnBlock::RejectedDraft {
            text: "It needs three crates.".to_string(),
            capability: "grounding".to_string(),
            reason: "\"three crates\" was never counted".to_string(),
            expanded: false,
        },
        TurnBlock::Incomplete {
            ending: TurnIncomplete {
                reason: IncompleteReason::Stalled,
                promised: "Let me read the remaining crates:".to_string(),
                recovery_spent: false,
            },
        },
        TurnBlock::Failed {
            source: AgentErrorSource::Run,
            message: "model: request: localhost:8000 refused the connection".to_string(),
        },
        TurnBlock::Cancelled { elapsed_ms: 12_000 },
        TurnBlock::System {
            text: "Permission mode is bypass for this session".to_string(),
        },
        TurnBlock::System {
            text: "Compacted 42 messages → 6".to_string(),
        },
        TurnBlock::System {
            text: "Saved as default: effort high".to_string(),
        },
    ];
    let lines = crate::scrollback::pending_lines(&mut app, WIDTH as usize);
    let rows: Vec<String> = crate::scrollback::wrap_rows(lines.clone(), WIDTH)
        .iter()
        .map(|line| line_text(line).trim_end().to_string())
        .collect();
    assert_eq!(
        rows,
        [
            "  ▌ What if acp needs to search the web?",
            "",
            &step_row("  ✓ Read    clients/acp/Cargo.toml", "31 lines · 9ms"),
            "  ↻ Draft rejected by grounding: \"three crates\" was never counted  ▸",
            "",
            "  ▲ Stopped before finishing",
            "    It said \"Let me read the remaining crates:\" but made no tool call.",
            "    enter resume  ·  /retry start over  ·  /model try another model",
            "",
            "  ✗ The turn failed",
            "    Model: request: localhost:8000 refused the connection.",
            "    enter try again  ·  /model change provider",
            "",
            "  ⊘ Stopped by you after 12s",
            "",
            "  → Permission mode is bypass for this session",
            "  → Compacted 42 messages → 6",
            "  → Saved as default: effort high",
        ]
    );
    // Colours: the incomplete title in `warn` bold, the error's in `err`
    // bold, the stop and the draft in `hint`, notices in `muted`.
    let row = |text: &str| {
        lines
            .iter()
            .find(|line| line_text(line).contains(text))
            .unwrap_or_else(|| panic!("no {text}"))
    };
    let title = row("Stopped before finishing");
    assert_eq!(title.spans[2].style.fg, Some(theme().warn));
    assert!(title.spans[2].style.add_modifier.contains(Modifier::BOLD));
    let failed = row("The turn failed");
    assert_eq!(failed.spans[2].style.fg, Some(theme().err));
    assert!(row("Stopped by you")
        .spans
        .iter()
        .filter(|span| !span.content.trim().is_empty())
        .all(|span| span.style.fg == Some(theme().hint)));
    assert!(row("Draft rejected")
        .spans
        .iter()
        .filter(|span| !span.content.trim().is_empty())
        .all(|span| span.style.fg == Some(theme().hint)));
    assert!(row("Saved as default")
        .spans
        .iter()
        .filter(|span| !span.content.trim().is_empty())
        .all(|span| span.style.fg == Some(theme().muted)));
    assert_eq!(row("It said").spans[1].style.fg, Some(theme().muted));
}

/// After a turn stopped before finishing, the empty input's hint row leads
/// with the problem's `enter` key, as its keys row in the transcript does.
#[test]
fn the_input_row_offers_the_problems_enter_key() {
    let mut app = status_app();
    app.turn.redo = Some(crate::keymap::Redo::Resume);
    let rows = draw_live_area(&mut app, WIDTH);
    assert!(
        rows.iter()
            .any(|row| row.starts_with("  enter resume  ·  / commands")),
        "{rows:#?}"
    );
    app.turn.redo = Some(crate::keymap::Redo::TryAgain);
    let rows = draw_live_area(&mut app, WIDTH);
    assert!(
        rows.iter()
            .any(|row| row.starts_with("  enter try again  ·  / commands")),
        "{rows:#?}"
    );
}
