//! The aside card (design spec §9.17): a side question and its answer, drawn
//! above the input in the live area and never printed into scrollback.
//!
//! ```text
//!   ╭─ Aside ────────────────────────────────────────── not saved ─╮
//!   │ what does --no-verify do?                                    │
//!   │                                                              │
//!   │ It skips the pre-commit and commit-msg hooks.                │
//!   ╰──────────────────────────────────────────────────────────────╯
//!   esc dismiss
//! ```
//!
//! The input keeps the keyboard, so the border is `line`, never `hint`
//! (§4 Focus). The card owns no blank rows: the live line's separator, or
//! the one before the input, sets it off. Its keys row names what `esc`
//! does now, from the keymap of the moment (§6.3): `dismiss` with nothing
//! over the card, else the step the ladder takes first (`close`, `deny`).

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph};

use crate::app::App;
use crate::glyph::Glyph;
use crate::keymap::{hint_line, Action, Binding, Key};
use crate::runtime::terminal::Frame;
use crate::sanitize::sanitize_text;
use crate::theme::theme;
use crate::ui_text::fit_line_to_width;
use agent::aside::Status as AsideStatus;

/// Cells from the section's edge to the card's border: the content column.
const MARGIN: u16 = 2;
/// Cells between the border and the card's text.
const PADDING: u16 = 1;
/// The answer shows at most this many rows; a longer one ends in `…`.
const ANSWER_ROWS: usize = 10;
/// The card's borders and its keys row, around its body.
const FRAME_ROWS: u16 = 3;

/// The words of the card's right-hand title.
const NOT_SAVED: &str = "not saved";

/// The rows the card takes at `width`: its borders, its body and the keys
/// row under it. Zero with no aside open.
pub(crate) fn height(app: &App, width: usize) -> u16 {
    if !app.aside.is_open() {
        return 0;
    }
    let rows = body(app, text_width(width)).len();
    u16::try_from(rows).map_or(u16::MAX, |rows| rows.saturating_add(FRAME_ROWS))
}

/// The rows the card keeps on a short screen (§7): its borders, its keys row
/// and its question. Zero with no aside open.
pub(crate) fn least_height(app: &App) -> u16 {
    if app.aside.is_open() {
        FRAME_ROWS + 1
    } else {
        0
    }
}

/// The columns of text inside the card at `width`.
fn text_width(width: usize) -> usize {
    width.saturating_sub(usize::from(2 * (MARGIN + 1 + PADDING)))
}

/// The card's rows between its borders: the question, a blank, then the
/// answer (or what stands in for it).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn body(app: &App, width: usize) -> Vec<Line<'static>> {
    let Some(aside) = app.aside.card() else {
        return Vec::new();
    };
    let t = theme();
    // The question as typed, its chips and tags in their colours over the
    // muted words (`tui::typed`): the side agent got the text they stand for.
    let question = sanitize_text(&aside.question).replace('\n', " ");
    let styles = crate::tui::typed::styles(&crate::tui::typed::Typed {
        text: &question,
        base: Style::default().fg(t.muted),
        verb_len: None,
        held: crate::tui::typed::EVERY_CHIP,
    });
    let chars: Vec<char> = question.chars().collect();
    let mut lines = vec![
        fit_line_to_width(Line::from(crate::tui::typed::spans(&chars, &styles)), width),
        Line::default(),
    ];
    match &aside.status {
        AsideStatus::Waiting => {
            let phase = (app.app_start.elapsed().as_millis() / 80) as usize;
            lines.push(Line::from(vec![
                Span::styled(Glyph::spinner(phase), Style::default().fg(t.accent)),
                Span::styled(" Thinking", Style::default().fg(t.muted)),
            ]));
        }
        AsideStatus::Answered(answer) => {
            // Wrapped once per width and kept on the aside (like a
            // question's diff), since the card is measured and drawn on
            // every frame.
            let cached = app
                .aside_rows
                .borrow()
                .as_ref()
                .filter(|(at, _)| *at == width)
                .map(|(_, rows)| rows.clone());
            let rows = cached.unwrap_or_else(|| {
                let rows = answer_rows(answer, width);
                app.aside_rows.replace(Some((width, rows.clone())));
                rows
            });
            lines.extend(rows);
        }
        AsideStatus::Failed(reason) => lines.push(Line::from(vec![
            Glyph::Failed.span(),
            Span::styled(
                sanitize_text(reason).into_owned(),
                Style::default().fg(t.muted),
            ),
        ])),
    }
    lines
}

/// The answer as assistant prose (§9.8), wrapped to `width`, at most
/// [`ANSWER_ROWS`] rows and then `…`.
fn answer_rows(answer: &str, width: usize) -> Vec<Line<'static>> {
    let columns = u16::try_from(width).unwrap_or(u16::MAX);
    let rendered = crate::markdown::render_markdown_block(&sanitize_text(answer), columns);
    let mut rows = crate::scrollback::wrap_rows(rendered, columns);
    // The markdown block ends in a blank row, which the card's border
    // already supplies.
    while rows.last().is_some_and(|row| row.width() == 0) {
        rows.pop();
    }
    if rows.len() > ANSWER_ROWS {
        rows.truncate(ANSWER_ROWS);
        // The cut may fall on the blank row between paragraphs; the `…`
        // belongs after the last row with words in it, and inside the width.
        while rows.last().is_some_and(|row| row.width() == 0) {
            rows.pop();
        }
        if let Some(mut last) = rows.pop() {
            last.spans
                .push(Span::styled(" …", Style::default().fg(theme().hint)));
            rows.push(fit_line_to_width(last, width));
        }
    }
    rows
}

/// Draw the open aside into `area` (its section).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn render(app: &App, frame: &mut Frame, area: Rect) {
    let t = theme();
    let card = Rect::new(
        area.x + MARGIN,
        area.y,
        area.width.saturating_sub(2 * MARGIN),
        area.height.saturating_sub(1),
    );
    let title = Line::from(vec![
        Span::raw(" "),
        Span::styled(
            agent::present::ASIDE,
            Style::default().fg(t.text).add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
    ]);
    let meta = Line::from(Span::styled(
        format!(" {NOT_SAVED} "),
        Style::default().fg(t.hint),
    ))
    .right_aligned();
    frame.render_widget(
        Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(t.line))
            .title_top(title)
            .title_top(meta),
        card,
    );
    let inner = Rect::new(
        card.x + 1 + PADDING,
        card.y + 1,
        card.width.saturating_sub(2 + 2 * PADDING),
        card.height.saturating_sub(2),
    );
    for (at, line) in body(app, inner.width as usize).into_iter().enumerate() {
        let Ok(offset) = u16::try_from(at) else { break };
        if offset >= inner.height {
            break;
        }
        let row = Rect::new(inner.x, inner.y + offset, inner.width, 1);
        frame.render_widget(Paragraph::new(line), row);
    }
    let keys = Rect::new(
        card.x,
        card.bottom(),
        card.width,
        u16::from(card.bottom() < area.bottom()),
    );
    // The card's keys, from the keymap of the context that has the keyboard:
    // `enter keep` while the input binds it (an answer, an empty input), and
    // what `esc` does now: dismiss, or the ladder's earlier step while a
    // sheet, a list or a question is over the card. With the shell card up
    // `esc` reaches it first (§6.2): its keys row says `esc skip`, so this
    // one does not say it again.
    let keymap = crate::events::keys::keymap(app);
    let bindings: Vec<Binding> = keymap
        .binding(Action::KeepAnswer)
        .into_iter()
        .chain(
            keymap
                .resolve(KeyEvent::from(KeyCode::Esc))
                .filter(|action| *action != Action::Skip)
                .map(|action| Binding::new(&[Key::ESC], action)),
        )
        .collect();
    frame.render_widget(
        Paragraph::new(hint_line(&bindings, keys.width as usize)),
        keys,
    );
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
        let t = theme();
        assert_eq!(buffer[(4, 1)].fg, t.muted, "the words");
        assert_eq!(buffer[(7, 1)].fg, t.chip_paste, "the chip's `[`");
        assert_eq!(buffer[(32, 1)].fg, t.chip_paste, "the chip's `]`");
        assert_eq!(buffer[(34, 1)].fg, t.muted, "the words after it");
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
}
