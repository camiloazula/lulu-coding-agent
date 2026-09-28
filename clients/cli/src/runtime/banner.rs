//! LULU banner.
//!
//! Two rendering choices worth preserving:
//!
//!   1. Glyph grids are 10 cols × 7 rows, `#` filled / `.` empty, with a
//!      deliberate blank row in the middle so each letter reads as two
//!      stacked bars + a foot.
//!
//!   2. Filled cells render as **background-colored spaces**, not as
//!      block (`█`) glyphs. Block glyphs render inconsistently across
//!      terminals — different cell widths, line-height padding, font
//!      rasterizer quirks. A space is a space everywhere; only the
//!      bg color changes, which makes the logo look identical across
//!      iTerm, Ghostty, Terminal.app, Alacritty, etc.
//!
//! The banner is produced as `Vec<Line>` and pushed into scrollback above
//! the inline viewport via `runtime::terminal::insert_before` after the
//! terminal is set up. Going through ratatui-managed scrollback (rather
//! than writing to stdout pre-setup) means resize-upward correctly pushes
//! banner rows into native scrollback instead of overwriting them.

use ratatui::{
    style::Style,
    text::{Line, Span},
};

use crate::theme::theme;

pub(crate) fn banner_lines(width: usize) -> Vec<Line<'static>> {
    let width = width.max(1);
    // Full art is 55 cells on its widest row (including version). On a narrow
    // pane, a compact wordmark keeps startup polished without hard-wrapping the
    // block-art into an unreadable second row.
    const FULL_BANNER_WIDTH: usize = 55;
    if width < FULL_BANNER_WIDTH {
        return vec![
            Line::raw(" "),
            crate::ui_text::fit_line_to_width(
                Line::from(vec![
                    Span::raw("  "),
                    Span::styled("LULU", Style::default().bg(theme().accent)),
                    Span::styled("  v0.1", Style::default().fg(theme().muted)),
                ]),
                width,
            ),
            Line::raw(" "),
            crate::ui_text::fit_line_to_width(
                Line::from(Span::styled(
                    "  Coding Agent for Local LLMs",
                    Style::default().fg(theme().muted),
                )),
                width,
            ),
            Line::raw(" "),
        ];
    }

    const L_GLYPH: [&str; 7] = [
        "##........",
        "##........",
        "##........",
        "..........",
        "##........",
        "##........",
        "##########",
    ];
    const U_GLYPH: [&str; 7] = [
        "##......##",
        "##......##",
        "##......##",
        "..........",
        "##......##",
        "##......##",
        "##########",
    ];
    let letters: [&[&str; 7]; 4] = [&L_GLYPH, &U_GLYPH, &L_GLYPH, &U_GLYPH];

    let mut out: Vec<Line<'static>> = Vec::with_capacity(10);
    // Leading blank line so the logo doesn't butt up against whatever
    // the shell printed just before launch (e.g. cargo's "Running …").
    out.push(Line::raw(" "));
    for r in 0..7 {
        let mut spans: Vec<Span<'static>> = Vec::new();
        spans.push(Span::raw("  "));
        for (li, glyph) in letters.iter().enumerate() {
            let src = glyph[r];
            let chars: Vec<char> = src.chars().collect();
            let mut i = 0;
            while i < chars.len() {
                let on = chars[i] == '#';
                let mut j = i;
                while j < chars.len() && (chars[j] == '#') == on {
                    j += 1;
                }
                let run = j - i;
                let text = " ".repeat(run);
                if on {
                    spans.push(Span::styled(text, Style::default().bg(theme().accent)));
                } else {
                    spans.push(Span::raw(text));
                }
                i = j;
            }
            if li < letters.len() - 1 {
                spans.push(Span::raw("  "));
            }
        }
        if r == 6 {
            spans.push(Span::raw("   "));
            spans.push(Span::styled("v0.1", Style::default().fg(theme().muted)));
        }
        out.push(Line::from(spans));
    }

    out.push(Line::raw(" "));
    out.push(Line::from(Span::styled(
        "  Coding Agent for Local LLMs",
        Style::default().fg(theme().muted),
    )));
    out.push(Line::raw(" "));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banner_never_exceeds_the_terminal_width() {
        for width in [1, 8, 24, 54, 55, 80] {
            let lines = banner_lines(width);
            assert!(
                lines
                    .iter()
                    .all(|line| crate::ui_text::line_width(line) <= width),
                "banner overflowed at {width} cells"
            );
        }
    }

    #[test]
    fn narrow_banner_uses_compact_wordmark() {
        let lines = banner_lines(30);
        let text = lines
            .iter()
            .flat_map(|line| line.spans.iter())
            .map(|span| span.content.as_ref())
            .collect::<String>();
        assert!(text.contains("LULU"));
        assert!(text.contains("Coding Agent for Local LLMs"));
        assert_eq!(lines.len(), 5);
    }
}
