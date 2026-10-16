//! The shell card (design spec §9.18): the `!cmd` runs that ask to be saved
//! into the conversation or left out, drawn above the input like the aside
//! card (§9.17) and never printed into scrollback.
//!
//! ```text
//!   ╭─ Shell ──────────────────────────── goes with your next message ─╮
//!   │ ✗ cargo test  412 lines                                          │
//!   │                                                                  │
//!   │ … 402 more lines                                                 │
//!   │ test result: FAILED. 11 passed; 1 failed                         │
//!   ╰──────────────────────────────────────────────────────────────────╯
//!   enter save  ·  esc leave out
//! ```
//!
//! One row per run asking. A run that ended while a turn ran is not printed
//! yet, so the card shows the last rows of the latest such run's output; a
//! run that ended between turns is in scrollback already, and its row is
//! enough. The input keeps the keyboard, so the border is `line` (§4 Focus).

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph};

use crate::app::shell::ShellRun;
use crate::app::App;
use crate::glyph::Glyph;
use crate::keymap::{hint_line, Action, Binding, Key};
use crate::runtime::terminal::Frame;
use crate::sanitize::sanitize_text;
use crate::theme::theme;
use crate::ui_text::fit_line_to_width;

/// Cells from the section's edge to the card's border: the content column.
const MARGIN: u16 = 2;
/// Cells between the border and the card's text.
const PADDING: u16 = 1;
/// The output shows at most this many of its last rows.
pub(crate) const OUTPUT_ROWS: usize = 10;
/// The card's borders and its keys row, around its body.
const FRAME_ROWS: u16 = 3;

/// The card's title.
const TITLE: &str = "Shell";
/// The words of the card's right-hand title: what `enter`, and sending,
/// do with the runs.
pub(crate) const GOES_WITH: &str = "goes with your next message";

/// The rows the card takes: its borders, its body and the keys row under
/// it. Zero with no run asking.
pub(crate) fn height(app: &App) -> u16 {
    if !app.shell.is_asking() {
        return 0;
    }
    u16::try_from(body(app, usize::MAX).len())
        .map_or(u16::MAX, |rows| rows.saturating_add(FRAME_ROWS))
}

/// The rows the card keeps on a short screen (§7): its borders, its keys
/// row and one row per run. Zero with no run asking.
pub(crate) fn least_height(app: &App) -> u16 {
    if !app.shell.is_asking() {
        return 0;
    }
    u16::try_from(app.shell.asking.len()).map_or(u16::MAX, |runs| runs.saturating_add(FRAME_ROWS))
}

/// A run's row: its glyph, the command in `muted`, its size in `hint`.
fn run_row(run: &ShellRun, width: usize) -> Line<'static> {
    let t = theme();
    let lines = run.output().lines().count();
    let size = match lines {
        0 => "no output".to_string(),
        1 => "1 line".to_string(),
        n => format!("{n} lines"),
    };
    let glyph = if run.failed() {
        Glyph::Failed
    } else {
        Glyph::Done
    };
    fit_line_to_width(
        Line::from(vec![
            glyph.span(),
            Span::styled(
                sanitize_text(run.command()).replace('\n', " "),
                Style::default().fg(t.muted),
            ),
            Span::styled(format!("  {size}"), Style::default().fg(t.hint)),
        ]),
        width,
    )
}

/// The card's rows between its borders: a row per run, then, for the
/// latest run not printed yet, a blank and the last [`OUTPUT_ROWS`] of its
/// output, after `… N more lines` when there are more.
fn body(app: &App, width: usize) -> Vec<Line<'static>> {
    let t = theme();
    let mut lines: Vec<Line<'static>> = app
        .shell
        .asking
        .iter()
        .map(|run| run_row(run, width))
        .collect();
    let Some(unprinted) = app.shell.asking.iter().rev().find(|run| !run.printed) else {
        return lines;
    };
    let output = sanitize_text(&unprinted.output()).into_owned();
    let rows: Vec<&str> = output.lines().collect();
    if rows.is_empty() {
        return lines;
    }
    lines.push(Line::default());
    let shown = rows.len().min(OUTPUT_ROWS);
    if rows.len() > shown {
        lines.push(Line::from(Span::styled(
            format!("… {} more lines", rows.len() - shown + 1),
            Style::default().fg(t.hint),
        )));
    }
    let skip = rows.len() - shown + usize::from(rows.len() > shown);
    lines.extend(rows[skip..].iter().map(|row| {
        fit_line_to_width(
            Line::from(Span::styled(
                (*row).to_string(),
                Style::default().fg(t.muted),
            )),
            width,
        )
    }));
    lines
}

/// Draw the card into `area` (its section).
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
            TITLE,
            Style::default().fg(t.text).add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
    ]);
    let meta = Line::from(Span::styled(
        format!(" {GOES_WITH} "),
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
    // Short of rows the card keeps its runs' rows and gives up the output
    // from its top, so the output's last rows stay.
    let mut lines = body(app, inner.width as usize);
    let runs = app.shell.asking.len();
    let over = lines.len().saturating_sub(inner.height as usize);
    if over > 0 && lines.len() > runs {
        let cut = over.min(lines.len() - runs);
        lines.drain(runs..runs + cut);
    }
    for (at, line) in lines.into_iter().enumerate() {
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
    // `enter save` while the input binds it (an empty input), and what `esc`
    // does now: leave out, or the ladder's earlier step while a sheet, a
    // list or a question is over the card.
    let keymap = crate::events::keys::keymap(app);
    let bindings: Vec<Binding> = keymap
        .binding(Action::SaveRun)
        .into_iter()
        .chain(
            keymap
                .resolve(KeyEvent::from(KeyCode::Esc))
                .map(|action| Binding::new(&[Key::ESC], action)),
        )
        .collect();
    frame.render_widget(
        Paragraph::new(hint_line(&bindings, keys.width as usize)),
        keys,
    );
}
