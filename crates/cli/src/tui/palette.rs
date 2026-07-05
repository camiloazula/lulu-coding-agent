//! Slash-command palette rendered directly below the input row.
//!
//! Layout: one entry per row, two columns, `/name` in PRIMARY on the left
//! padded to align all descriptions, description in `DIM_COLOR` on the
//! right. The currently-selected row carries a `→` prefix and bold name;
//! non-selected rows carry a two-space gutter.
//!
//! Height: `min(matches, PALETTE_MAX)` rows when open, 0 otherwise.
//! The layout in `tui::mod` reserves exactly that height so the input
//! stays one row above the palette and the status row stays below.

use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::app::App;
use crate::slash::{cmd_matches, Cmd};
use crate::theme::{DIM_COLOR, PRIMARY, SECONDARY};

/// Maximum number of palette entries shown at once.
pub(crate) const PALETTE_MAX: usize = 8;

/// Number of rows the palette needs given the current `app.input_buf`.
/// Returns 0 when there's nothing to show (no `/`, no matches). Stays
/// open during streaming too — the user can compose a slash command for
/// the next turn while the current one is still running.
pub(crate) fn palette_height(app: &App) -> u16 {
    let matches = cmd_matches(app);
    matches.len().min(PALETTE_MAX) as u16
}

pub(crate) fn render_palette(app: &App, frame: &mut crate::runtime::terminal::Frame, area: Rect) {
    if area.height == 0 {
        return;
    }
    let matches: Vec<Cmd> = cmd_matches(app);
    if matches.is_empty() {
        return;
    }

    let total = matches.len();
    let page = total.min(PALETTE_MAX);
    let clamp = (app.palette_idx.max(0) as usize).min(total.saturating_sub(1));
    // Scroll the visible window so the selected row stays in view — without
    // this the palette always showed the first PALETTE_MAX rows and the
    // cursor vanished once the selection scrolled past them.
    let offset = crate::panels::scroll_offset(total, page, clamp);
    // Column widths: align all descriptions on the right side of the longest
    // /name. Measured across ALL matches so the columns don't jitter while
    // scrolling. `+ 4` adds a comfortable gap between columns.
    let name_col = matches.iter().map(|c| c.name.len()).max().unwrap_or(8) + 4;

    // The typed verb (mirrors `cmd_matches`' own extraction) — the characters
    // that prefix each command name are highlighted as the live match.
    let match_len = app
        .input_buf
        .strip_prefix('/')
        .and_then(|rest| rest.split_whitespace().next())
        .unwrap_or("")
        .chars()
        .count();

    let lines: Vec<Line<'static>> = matches
        .iter()
        .skip(offset)
        .take(page)
        .enumerate()
        .map(|(i, cmd)| {
            let selected = offset + i == clamp;
            let indicator = if selected { "→ " } else { "  " };
            let name_style = if selected {
                Style::default().fg(PRIMARY).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(PRIMARY)
            };
            // Split the name into the matched prefix + the rest; pad the tail
            // so the description column stays aligned across every row.
            let name_len = cmd.name.chars().count();
            let hit = match_len.min(name_len);
            let matched: String = cmd.name.chars().take(hit).collect();
            let rest: String = cmd.name.chars().skip(hit).collect();
            let pad = " ".repeat(name_col.saturating_sub(name_len));
            let mut spans = vec![
                Span::styled(
                    indicator.to_string(),
                    Style::default().fg(if selected { PRIMARY } else { DIM_COLOR }),
                ),
                Span::styled("/".to_string(), name_style),
            ];
            if hit > 0 {
                let mut hl = Style::default()
                    .fg(SECONDARY)
                    .add_modifier(Modifier::UNDERLINED);
                if selected {
                    hl = hl.add_modifier(Modifier::BOLD);
                }
                spans.push(Span::styled(matched, hl));
            }
            spans.push(Span::styled(format!("{rest}{pad}"), name_style));
            spans.push(Span::styled(
                cmd.desc.clone(),
                Style::default().fg(DIM_COLOR),
            ));
            Line::from(spans)
        })
        .collect();

    frame.render_widget(Paragraph::new(lines), area);
}
