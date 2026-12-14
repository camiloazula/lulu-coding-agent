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
mod tests;
