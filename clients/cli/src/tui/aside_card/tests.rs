//! The aside card drawn: its keys row, waiting, failed and answered, cuts, narrow terminals.

use std::sync::Arc;

use ratatui::buffer::Buffer;

use super::*;

fn test_app() -> App {
    App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        Vec::new(),
    )
}

fn answered(question: &str, answer: &str) -> App {
    let mut app = test_app();
    let id = app.open_aside(question);
    app.settle_aside(id, Ok(answer.to_string()));
    app
}

/// With the shell card up, `esc` is its (it skips the runs first, §6.2):
/// the shell card's keys row says `esc skip`, and the aside card's does
/// not say it again.
#[test]
fn the_keys_row_leaves_esc_to_the_shell_card_above_it() {
    let mut app = answered("why?", "Because.");
    app.shell_run_finished(crate::turn::local_tool_block(
        crate::turn::step::LOCAL_RUN,
        serde_json::json!({ "value": "ls" }),
        crate::turn::ToolStatus::Done,
        "out",
        Some(5),
    ));
    let keys = rows(&drawn(&app, 60)).last().cloned().unwrap_or_default();
    assert!(!keys.contains("esc"), "{keys:?}");
    assert!(!keys.contains("keep"), "enter saves the runs: {keys:?}");
}

/// The card drawn into exactly the rows it asks for at `width`.
fn drawn(app: &App, width: u16) -> Buffer {
    let rows = height(app, usize::from(width));
    let mut buffer = Buffer::empty(Rect::new(0, 0, width, rows));
    let mut frame = Frame::for_test(&mut buffer);
    render(app, &mut frame, Rect::new(0, 0, width, rows));
    buffer
}

fn rows(buffer: &Buffer) -> Vec<String> {
    (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect()
}

#[test]
fn no_aside_takes_no_rows() {
    assert_eq!(height(&test_app(), 100), 0);
}

/// The question keeps the colours it was typed in (§9.17): a chip in its
/// own colour over the muted words.
#[test]
fn the_question_colours_its_chips() {
    let app = answered("is [Pasted text #1 · 9 lines] the same bug?", "Yes.");
    let buffer = drawn(&app, 70);
    let row = &rows(&buffer)[1];
    assert!(
        row.starts_with("  │ is [Pasted text #1 · 9 lines] the same bug?"),
        "{row:?}"
    );
    let current_theme = theme();
    assert_eq!(buffer[(4, 1)].fg, current_theme.muted, "the words");
    assert_eq!(
        buffer[(7, 1)].fg,
        current_theme.chip_paste,
        "the chip's `[`"
    );
    assert_eq!(
        buffer[(32, 1)].fg,
        current_theme.chip_paste,
        "the chip's `]`"
    );
    assert_eq!(
        buffer[(34, 1)].fg,
        current_theme.muted,
        "the words after it"
    );
}

/// The spec's card (§9.17): the title with `not saved`, the question in
/// the content column, a blank, the answer, the border, the keys row.
#[test]
fn an_answered_card_is_a_titled_box_with_its_keys_row_under_it() {
    let app = answered("what does --no-verify do?", "It skips the hooks.");
    let rows = rows(&drawn(&app, 60));

    assert_eq!(rows.len(), 6);
    assert!(rows[0].starts_with("  ╭ Aside ─"), "{rows:#?}");
    assert!(rows[0].ends_with("─ not saved ╮"), "{rows:#?}");
    assert!(
        rows[1].starts_with("  │ what does --no-verify do?"),
        "{rows:#?}"
    );
    assert!(rows[1].ends_with('│'), "{rows:#?}");
    assert_eq!(
        rows[1].chars().count(),
        58,
        "two columns each side: {rows:#?}"
    );
    assert_eq!(rows[2], format!("  │{}│", " ".repeat(54)));
    assert!(rows[3].starts_with("  │ It skips the hooks."), "{rows:#?}");
    assert!(
        rows[4].starts_with("  ╰─") && rows[4].ends_with("─╯"),
        "{rows:#?}"
    );
    assert_eq!(rows[5], "  enter keep  ·  esc dismiss");
}

#[test]
fn a_waiting_card_says_it_is_thinking() {
    let mut app = test_app();
    app.open_aside("why?");
    let rows = rows(&drawn(&app, 60));

    assert!(rows[3].contains("Thinking"), "{rows:#?}");
}

#[test]
fn a_failed_card_gives_the_reason_after_the_failure_glyph() {
    let mut app = test_app();
    let id = app.open_aside("why?");
    app.settle_aside(id, Err("The model gave no answer.".to_string()));
    let rows = rows(&drawn(&app, 60));

    assert!(rows[3].contains("✗ The model gave no answer."), "{rows:#?}");
}

/// What the model wrote reaches a terminal: no control byte or escape
/// sequence of it survives into a cell.
#[test]
fn the_answer_and_the_question_carry_no_terminal_control_codes() {
    let app = answered(
        "what\u{1b}[2J?",
        "fine\u{1b}]0;owned\u{7} \u{1b}[31mred\u{1b}[0m",
    );
    let buffer = drawn(&app, 60);

    for cell in buffer.content() {
        assert!(
            !cell.symbol().chars().any(char::is_control),
            "{:?}",
            cell.symbol()
        );
    }
}

/// A long answer ends at ten rows with `…`, so the card cannot push the
/// input off a short screen.
#[test]
fn a_long_answer_is_cut_with_an_ellipsis() {
    let app = answered("q?", &"line\n\n".repeat(40));
    let rows = rows(&drawn(&app, 60));

    assert!(rows.len() <= 2 + 2 + ANSWER_ROWS + 1, "{rows:#?}");
    let last = &rows[rows.len() - 3];
    assert!(last.contains("line …"), "{rows:#?}");
    assert_eq!(
        rows.iter().filter(|row| row.contains('…')).count(),
        1,
        "only the last row"
    );
}

/// At every width the card stays inside it, and the answer wraps there.
#[test]
fn the_card_fits_a_narrow_terminal() {
    let app = answered(
        "what does --no-verify do?",
        "It skips the pre-commit and commit-msg hooks, so a commit goes through.",
    );
    for width in [30_u16, 40, 60, 80, 120] {
        let buffer = drawn(&app, width);
        let drawn_rows = rows(&buffer);
        assert_eq!(
            u16::try_from(drawn_rows.len()).unwrap(),
            height(&app, usize::from(width)),
            "{width}"
        );
        for row in &drawn_rows {
            assert!(row.chars().count() <= usize::from(width), "{width}: {row}");
        }
    }
    let narrow = height(&app, 30);
    let wide = height(&app, 120);
    assert!(narrow > wide, "the answer wraps: {narrow} rows vs {wide}");
}

/// The `…` stays inside the card when the cut falls on a full row.
#[test]
fn the_ellipsis_fits_when_the_last_row_is_full() {
    // 52 columns of text inside a 60-column card: each row is full.
    let full = format!("{}\n\n", "x".repeat(52)).repeat(12);
    let app = answered("q?", &full);
    let rows = rows(&drawn(&app, 60));

    let last = rows
        .iter()
        .rfind(|row| row.contains('x'))
        .expect("an answer row");
    assert!(last.contains('…'), "{last}");
    assert!(last.ends_with('│'), "inside the border: {last}");
    assert_eq!(last.chars().count(), 58, "{last}");
}

/// The keys row is the keymap's: `enter keep` only while the input binds
/// it (an answer, nothing typed), and what `esc` does now: with a sheet
/// over the card it closes the sheet first (the ladder, §6.2), and the
/// row says so.
#[test]
fn the_keys_row_follows_the_keymap() {
    let mut app = test_app();
    app.open_aside("why?");
    assert_eq!(
        rows(&drawn(&app, 60)).last().map(String::as_str),
        Some("  esc dismiss"),
        "nothing to keep yet"
    );

    let mut app = answered("why?", "Because.");
    assert_eq!(
        rows(&drawn(&app, 60)).last().map(String::as_str),
        Some("  enter keep  ·  esc dismiss")
    );
    app.composer.input_buf = "draft".to_string();
    assert_eq!(
        rows(&drawn(&app, 60)).last().map(String::as_str),
        Some("  esc dismiss"),
        "enter sends the draft"
    );
    app.composer.input_buf.clear();

    app.panel =
        crate::panels::ActivePanel::settings(crate::panels::ProfileSheet::new(app.profile()));
    let keys = rows(&drawn(&app, 60)).last().cloned().unwrap_or_default();
    assert_eq!(keys, "  esc close", "the sheet closes first");

    app.panel = crate::panels::ActivePanel::None;
    app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
        1,
        "read",
        serde_json::Value::Null,
    ));
    let keys = rows(&drawn(&app, 60)).last().cloned().unwrap_or_default();
    assert_eq!(keys, "  esc deny", "the question answers first");
}
