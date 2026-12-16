//! The transcript as the `working`, `done` and `states` mockups draw it
//! (design spec §9.4–§9.6, §9.9, §9.10): what a flush prints into scrollback,
//! row for row, blank rows included, and the live area under it.

use std::time::{Duration, Instant};

use agent::{IncompleteReason, TurnIncomplete};
use ratatui::style::Modifier;
use ratatui::text::Line;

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

pub(super) fn step(
    name: &str,
    args: serde_json::Value,
    result: Option<&str>,
    ms: u64,
) -> TurnBlock {
    TurnBlock::ToolCall {
        label: crate::registration::label_of(name, &args),
        call_id: String::new(),
        name: name.to_string(),
        args,
        status: ToolStatus::Done,
        result: result.map(ToString::to_string),
        progress: agent::turn::Progress::default(),
        elapsed_ms: Some(ms),
    }
}

/// `block`, a step, held back by lulu (a guard): settled as a notice.
fn held(mut block: TurnBlock) -> TurnBlock {
    if let TurnBlock::ToolCall { status, .. } = &mut block {
        *status = ToolStatus::Held(agent::Held::NoProgress);
    }
    block
}

/// `block`, a step, settled as a failure.
fn failed(mut block: TurnBlock) -> TurnBlock {
    if let TurnBlock::ToolCall { status, .. } = &mut block {
        *status = ToolStatus::Error;
    }
    block
}

pub(super) fn read(path: &str, lines: u64, ms: u64) -> TurnBlock {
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

pub(super) fn message(text: &str) -> TurnBlock {
    TurnBlock::UserBar {
        text: text.to_string(),
        verb_len: None,
    }
}

/// The working mockup: your message in full, the thought, the steps with
/// three reads folded, the answer so far, and the step running now over the
/// live line.
#[test]
fn the_transcript_matches_the_working_mockup() {
    let mut app = status_app();
    app.start_stream();
    app.conversation.transcript.pending_blocks = vec![
        message(
            "Add a --json flag to the status command. Keep the table as the\n\
             default output, and cover it with a test.",
        ),
        TurnBlock::Thinking {
            text: "The table printer is called unconditionally.".to_string(),
            elapsed_ms: Some(3_000),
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
            "  ✻ Thought for 3s  ▸",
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
    app.conversation.transcript.active_block = Some(TurnBlock::ToolCall {
        label: crate::registration::label_of(
            "bash",
            &serde_json::json!({ "command": "cargo test -p lulu status" }),
        ),
        call_id: "run".to_string(),
        name: "bash".to_string(),
        args: serde_json::json!({ "command": "cargo test -p lulu status" }),
        status: ToolStatus::Running,
        result: None,
        progress: agent::turn::Progress::default(),
        elapsed_ms: None,
    });
    app.start_active_tool_at(Instant::now().checked_sub(Duration::from_millis(4_200)));
    app.turn.stream_start = Instant::now().checked_sub(Duration::from_secs(14));
    app.turn.stream_out_tokens = 3_100;
    set_input(&mut app, "also mention it in --help");
    let rows = draw_live_area(&mut app, WIDTH);
    let run = step_row("  ⊙ Run     cargo test -p lulu status", "running 4s");
    let at = rows
        .iter()
        .position(|row| *row == run)
        .unwrap_or_else(|| panic!("{rows:#?}"));
    assert_eq!(rows[at + 1], "  ⠋ Running  14s · 3.1k tokens · esc stop");
    // The input holds text, so there is no hint row: the status line offers
    // the step to open.
    assert!(
        rows.iter()
            .any(|row| row.starts_with("│ ‖ Manual") && row.contains("ctrl+o expand  ◑ 42% │")),
        "{rows:#?}"
    );
}

/// A live turn's footer, printed when it ends, says what its work came to
/// as the reducer counted it: its steps and the lines its edit changed, then
/// its time and tokens (§8, §9.8).
#[tokio::test]
async fn a_live_turns_footer_says_its_steps_and_lines() {
    use crate::events::agent_events::apply_agent_event;
    use agent::AgentEvent;
    let mut app = status_app();
    app.start_stream();
    let args = serde_json::json!({ "path": "src/a.rs" });
    for event in [
        AgentEvent::ToolStart {
            name: "edit".to_string(),
            label: agent::capabilities_core::tool_label("edit", &args),
            args: args.clone(),
            call_id: "e1".to_string(),
        },
        AgentEvent::ToolEnd {
            call_id: "e1".to_string(),
            result: serde_json::json!({
                "code": "ok",
                "data": { "path": "src/a.rs", "before": "one\n", "after": "two\nthree\n" },
            })
            .to_string(),
            held: None,
        },
        AgentEvent::TextDelta {
            data: "Renamed it.".to_string(),
        },
        AgentEvent::Done {
            input_tokens: 1_800,
            output_tokens: 312,
        },
        AgentEvent::TurnIdle,
    ] {
        apply_agent_event(&mut app, event).await;
    }
    let rows = printed(&mut app);
    let footer = rows
        .iter()
        .find(|row| row.ends_with("1.8k in · 312 out"))
        .unwrap_or_else(|| panic!("{rows:#?}"));
    assert!(footer.starts_with("  1 step · +2 −1 · "), "{footer}");
    assert_eq!(
        footer.trim().split(" · ").count(),
        5,
        "steps, lines, the time once, tokens in and out: {footer}"
    );
}

/// The done mockup: a finished run, the answer, the turn footer in `hint`,
/// then your follow-up, one blank row between blocks.
#[test]
fn the_transcript_matches_the_done_mockup() {
    let mut app = status_app();
    app.start_stream();
    app.conversation.transcript.pending_blocks = vec![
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
            work: agent::turn::Tally {
                steps: 1,
                ..agent::turn::Tally::default()
            },
        },
        message("also mention it in --help"),
        TurnBlock::Text {
            text: "Added a line for `--json` to `lulu status --help`.".to_string(),
        },
        TurnBlock::Stats {
            in_tok: 2_000,
            out_tok: 64,
            elapsed_ms: 1_100,
            work: agent::turn::Tally::default(),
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
            "  1 step · 5.4s · 1.8k in · 312 out",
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
    app.conversation.transcript.pending_blocks = states_blocks();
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
            "  ✗ Run     cargo test                                                                                           11.4s",
            "    └ Stopped before it finished",
            &step_row("  → Read    clients/acp/Cargo.toml", "held by lulu"),
            "    └ lulu held this call: it would return what the model already has",
            "",
            "  ⊘ Stopped by you after 12s",
            "",
            "  → Saved as default: permission mode bypass",
            "  → Compacted 42 messages → 6",
            "  → Saved as default: effort high for openai",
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
    // A call lulu held back is a notice: the muted arrow, its output row in
    // `hint`, and nothing in `err`.
    let held = row("held by lulu");
    assert_eq!(held.spans[1].style.fg, Some(theme().muted));
    assert!(held
        .spans
        .iter()
        .all(|span| span.style.fg != Some(theme().err)));
    assert_eq!(
        row("lulu held this call").spans[2].style.fg,
        Some(theme().hint)
    );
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

/// The states mockup's blocks: a rejected draft beside the step before it,
/// the three problem shapes, the stop and three notices.
pub(super) fn states_blocks() -> Vec<TurnBlock> {
    vec![
        message("What if acp needs to search the web?"),
        read("clients/acp/Cargo.toml", 31, 9),
        TurnBlock::RejectedDraft {
            text: "It needs three crates.".to_string(),
            capability: "grounding".to_string(),
            reason: "\"three crates\" was never counted".to_string(),
            continues: false,
        },
        TurnBlock::Incomplete {
            ending: TurnIncomplete {
                reason: IncompleteReason::Stalled,
                promised: "Let me read the remaining crates:".to_string(),
                recovery_spent: false,
            },
        },
        TurnBlock::Failed {
            failure: crate::turn::Failure::Run,
            message: "model: request: localhost:8000 refused the connection".to_string(),
        },
        // A step the stop settled (§9.6): failed, saying why.
        failed(step(
            "bash",
            serde_json::json!({ "command": "cargo test" }),
            Some(&agent::present::unfinished_step(
                agent::present::STEP_STOPPED,
            )),
            11_400,
        )),
        // A call lulu held back (§9.6): a notice, never a failure, and the
        // words are lulu's for the person, not the guard's text for the model.
        held(step(
            "read",
            serde_json::json!({ "path": "clients/acp/Cargo.toml" }),
            Some(&agent::capabilities_core::error_envelope(
                "you already have this, so it was not run: your last 8 read and search calls \
                 found nothing new. Read something you have not seen yet, or answer with what \
                 you have.",
            )),
            0,
        )),
        TurnBlock::Cancelled { elapsed_ms: 12_000 },
        TurnBlock::System {
            text: "Saved as default: permission mode bypass".to_string(),
        },
        TurnBlock::System {
            text: "Compacted 42 messages → 6".to_string(),
        },
        TurnBlock::System {
            text: agent::commands::plan::effort_message("high", "openai", false),
        },
    ]
}

/// The status line's slot offers `ctrl+o expand` once there is a step to
/// open, in place of `? keys`, and not before: with no step the key is
/// unbound, so the slot does not show it (§9.2).
#[test]
fn the_status_slot_offers_ctrl_o_expand_once_there_is_a_step() {
    let mut app = status_app();
    let slot = |app: &mut crate::app::App| {
        let buffer = live_area_buffer(app, 120);
        let status = status_row(&buffer);
        assert!(status.ends_with("◑ 42%"), "{status}");
        status
    };
    let status = slot(&mut app);
    assert!(status.ends_with("? keys  ◑ 42%"), "{status}");
    assert!(!status.contains("ctrl+o"), "{status}");
    app.conversation
        .transcript
        .pending_blocks
        .push(crate::app::detail_view::tests::run("cargo test", 3));
    let status = slot(&mut app);
    assert!(status.ends_with("ctrl+o expand  ◑ 42%"), "{status}");
    assert!(!status.contains("? keys"), "{status}");
}

/// Assistant text streams into the live area (§9.8): the block being written
/// sits over the live line, drawn as it will be printed (inline code in
/// `accent` on `accent_soft`, a list's `•` in `hint`); a block that closed is
/// printed once and leaves the live area.
#[test]
fn streaming_text_is_drawn_live_until_its_block_closes() {
    let mut app = status_app();
    app.start_stream();
    app.turn.stream_start = Instant::now().checked_sub(Duration::from_secs(14));
    app.turn.stream_out_tokens = 3_100;
    // Text streams: its deltas set the live line to `Writing`.
    app.turn.phase = crate::app::Phase::Writing;
    app.append_text("**Done.** `lulu status --json` prints the report.\n\n- Added a `json` flag");
    assert_eq!(
        printed(&mut app),
        ["  Done. lulu status --json prints the report.", ""]
    );

    let buffer = live_area_buffer(&mut app, WIDTH);
    let text = rows(&buffer);
    assert_eq!(
        text[..2],
        [
            "    • Added a json flag",
            "  ⠋ Writing  14s · 3.1k tokens · esc stop"
        ],
        "{text:#?}"
    );
    let y = (0..buffer.area.height)
        .find(|&y| row_at(&buffer, y).contains("Added"))
        .unwrap();
    let cell = |symbol: &str| {
        (0..WIDTH)
            .find(|&x| buffer[(x, y)].symbol() == symbol)
            .unwrap_or_else(|| panic!("no {symbol}"))
    };
    assert_eq!(style_at(&buffer, cell("•"), y).fg, Some(theme().hint));
    let code = style_at(&buffer, cell("j"), y);
    assert_eq!(
        (code.fg, code.bg),
        (Some(theme().accent), Some(theme().accent_soft))
    );
    assert_eq!(
        row_at(&buffer, y + 1),
        "",
        "one blank row before the live line"
    );

    app.append_text("\n\nNext");
    assert_eq!(printed(&mut app), ["    • Added a json flag", ""]);
    let text = draw_live_area(&mut app, WIDTH);
    assert_eq!(text[0], "  Next", "{text:#?}");
    assert!(!text.iter().any(|row| row.contains("Added")), "{text:#?}");
}

/// The diffs mockup's edit of `http.rs`: lines 38 to 43 of a longer file,
/// before and after.
fn http_rs() -> (String, String) {
    let mut before = (1..=37)
        .map(|at| format!("// line {at}\n"))
        .collect::<Vec<_>>()
        .concat();
    before.push_str(
        "pub(crate) fn client(cfg: &Config) -> Result<Client> {\n\
         \x20   let timeout = Duration::from_secs(30);\n\
         \x20   Client::builder()\n\
         \x20       .timeout(timeout)\n\
         \x20       .build()\n\
         }\n",
    );
    let after = before
        .replace("from_secs(30)", "from_secs(cfg.timeout_secs)")
        .replace(
            "        .timeout(timeout)\n",
            "        .timeout(timeout)\n        .connect_timeout(Duration::from_secs(5))\n",
        );
    (before, after)
}

/// The diffs mockup as scrollback gets it, and the lines behind the rows.
fn diffs_mockup() -> (Vec<String>, Vec<Line<'static>>) {
    let mut app = status_app();
    app.conversation.transcript.pending_blocks = diffs_blocks();
    let lines = crate::scrollback::pending_lines(&mut app, WIDTH as usize);
    let rows = crate::scrollback::wrap_rows(lines.clone(), WIDTH)
        .iter()
        .map(|line| line_text(line).trim_end().to_string())
        .collect();
    (rows, lines)
}

/// The diffs mockup's blocks: your message, the edit of `http.rs` and the
/// new `timeouts.rs`.
pub(super) fn diffs_blocks() -> Vec<TurnBlock> {
    let (before, after) = http_rs();
    let edit = serde_json::json!({
        "code": "ok",
        "data": { "path": "sdk/providers/src/http.rs", "before": before, "after": after }
    });
    let mut timeouts = String::from(
        "//! Request timeouts, in seconds.\n\
         pub const DEFAULT_TIMEOUT_SECS: u64 = 30;\n\
         pub const CONNECT_TIMEOUT_SECS: u64 = 5;\n",
    );
    timeouts.push_str(&"\n".repeat(21));
    let create = serde_json::json!({
        "code": "ok",
        "data": { "path": "sdk/config/src/timeouts.rs", "after": timeouts, "created": true }
    });
    vec![
        message("Make the request timeout configurable, with a separate connect timeout."),
        step(
            "edit",
            serde_json::json!({ "path": "sdk/providers/src/http.rs" }),
            Some(&edit.to_string()),
            22,
        ),
        step(
            "write",
            serde_json::json!({ "path": "sdk/config/src/timeouts.rs" }),
            Some(&create.to_string()),
            4,
        ),
    ]
}

/// The background of the cells holding `text` in the row holding `row`.
fn bg_in(lines: &[Line<'static>], row: &str, text: &str) -> Option<Color> {
    let line = lines
        .iter()
        .find(|line| line_text(line).contains(row))
        .unwrap_or_else(|| panic!("no row {row}"));
    line.spans
        .iter()
        .find(|span| span.content.contains(text))
        .unwrap_or_else(|| panic!("no {text} in {row}"))
        .style
        .bg
}

/// The diffs mockup (§9.7) in dark, light and colour-blind: the edit's step
/// row with its counts, the hunk header, the number, sign and code columns,
/// the changed words on their stronger tint, and the new file folded after
/// 3 rows, each diff a block of its own.
#[test]
fn the_transcript_matches_the_diffs_mockup() {
    for (mode, diffs) in [
        (Background::Dark, DiffPalette::Standard),
        (Background::Light, DiffPalette::Standard),
        (Background::Dark, DiffPalette::ColourBlindSafe),
        (Background::Light, DiffPalette::ColourBlindSafe),
    ] {
        let theme = Theme::new(mode, Depth::TrueColor, diffs);
        let case = format!("{mode:?} {diffs:?}");
        let (rows, lines) = with_theme(theme, diffs_mockup);
        assert_eq!(
            rows,
            [
                "  ▌ Make the request timeout configurable, with a separate connect timeout.",
                "",
                &step_row("  ✓ Edit    sdk/providers/src/http.rs", "+2 −1 · 22ms"),
                "             ⋯ fn client · lines 38–43",
                "       38    pub(crate) fn client(cfg: &Config) -> Result<Client> {",
                "       39 −      let timeout = Duration::from_secs(30);",
                "       39 +      let timeout = Duration::from_secs(cfg.timeout_secs);",
                "       40        Client::builder()",
                "       41            .timeout(timeout)",
                "       42 +          .connect_timeout(Duration::from_secs(5))",
                "       43            .build()",
                "",
                &step_row("  ✓ Create  sdk/config/src/timeouts.rs", "+24 · 4ms"),
                "        1 +  //! Request timeouts, in seconds.",
                "        2 +  pub const DEFAULT_TIMEOUT_SECS: u64 = 30;",
                "        3 +  pub const CONNECT_TIMEOUT_SECS: u64 = 5;",
                "             … 21 more lines  ctrl+o expand",
            ],
            "{case}"
        );
        // Changed rows on their tint, the changed words on the stronger one,
        // context rows on none.
        assert_eq!(bg_in(&lines, "39 −", "let"), Some(theme.diff_del), "{case}");
        assert_eq!(
            bg_in(&lines, "39 −", "30"),
            Some(theme.diff_del_word),
            "{case}"
        );
        assert_eq!(bg_in(&lines, "39 +", "let"), Some(theme.diff_add), "{case}");
        assert_eq!(
            bg_in(&lines, "39 +", "cfg"),
            Some(theme.diff_add_word),
            "{case}"
        );
        assert_eq!(
            bg_in(&lines, "39 +", "timeout_secs"),
            Some(theme.diff_add_word),
            "{case}"
        );
        assert_eq!(
            bg_in(&lines, "42 +", "connect_timeout"),
            Some(theme.diff_add),
            "{case}"
        );
        assert_eq!(bg_in(&lines, "40 ", "Client"), None, "{case}");
        // Signs in their colours, the header in `hint`.
        let sign = |row: &str, sign: &str| {
            lines
                .iter()
                .find(|line| line_text(line).contains(row))
                .and_then(|line| line.spans.iter().find(|span| span.content == sign))
                .and_then(|span| span.style.fg)
        };
        assert_eq!(sign("39 −", "−"), Some(theme.sign_del), "{case}");
        assert_eq!(sign("42 +", "+"), Some(theme.sign_add), "{case}");
        assert_eq!(sign("1 +", "+"), Some(theme.sign_add), "{case}");
        let header = lines
            .iter()
            .find(|line| line_text(line).contains("⋯ fn client"))
            .unwrap();
        assert_eq!(header.spans[1].style.fg, Some(theme.hint), "{case}");
    }
}

/// In 256-colour dark mode diff rows are not tinted; the changed words are.
#[test]
fn in_256_colour_dark_only_the_changed_words_are_tinted() {
    let theme = Theme::new(Background::Dark, Depth::Ansi256, DiffPalette::Standard);
    let (_, lines) = with_theme(theme, diffs_mockup);
    assert_eq!(bg_in(&lines, "39 −", "let"), None);
    assert_eq!(bg_in(&lines, "39 +", "let"), None);
    assert_eq!(bg_in(&lines, "42 +", "connect_timeout"), None);
    assert_eq!(bg_in(&lines, "1 +", "Request"), None);
    assert_eq!(bg_in(&lines, "39 −", "30"), Some(theme.diff_del_word));
    assert_eq!(bg_in(&lines, "39 +", "cfg"), Some(theme.diff_add_word));
    assert_ne!(
        theme.diff_add_word,
        Color::Reset,
        "256 colours paint the words"
    );
}
