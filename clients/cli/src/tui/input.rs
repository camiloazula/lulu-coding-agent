//! Build the input row(s) and locate the cursor for the terminal to
//! draw natively. The `❯ ` prefix lives on row 0; continuation rows
//! added by Shift+Enter get a two-space indent so the text column stays
//! aligned with the first row.
//!
//! We no longer insert a `│` glyph at the cursor position — instead we
//! return the (col, row) of the cursor relative to the input area's
//! top-left so the caller can place the terminal's own cursor via
//! `Frame::set_cursor_position`. That cursor sits between cells (or
//! over a cell, depending on the terminal's cursor style) without
//! consuming a character width, and the terminal handles blinking.

use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};
use unicode_width::UnicodeWidthChar;

use crate::app::App;
use crate::slash;
use crate::theme::theme;

/// Width of the row prefix (`❯ ` or `  `). The cursor's x offset
/// includes this — `cursor_x = PREFIX_WIDTH + cursor_col`.
const PREFIX_WIDTH: u16 = 2;

/// One visual (post-wrap) layout of the input buffer: the rows to render plus
/// the caret's position within them, all in *visual* coordinates (soft-wrap and
/// hard `\n` already applied). Pure data so [`wrap_rows`] can be unit-tested
/// without an `App`.
struct WrapResult {
    /// Visual rows, each already ≤ `text_width` display columns; ≥ 1 row.
    rows: Vec<Vec<char>>,
    /// Caret's row within `rows`.
    cursor_row: usize,
    /// Caret's display-column within its row (before the prefix is added).
    cursor_col: usize,
}

/// Lay `input` out into visual rows no wider than `text_width` display columns —
/// breaking on hard `\n` and soft-wrapping anything longer — and locate the
/// caret (`cursor_pos`, a char index) in the resulting grid.
///
/// Char-wrap by *display* width: wide glyphs (CJK/emoji) count as 2 and
/// zero-width marks as 0, so the caret maps 1:1 to where the terminal draws, and
/// a run with no spaces still wraps (a raw terminal would). The caret is placed
/// at its insertion point — where the next typed char would land — so filling a
/// row exactly moves it to column 0 of a fresh row rather than one past the edge.
#[allow(
    clippy::unwrap_used,
    reason = "`rows` is seeded with one element and only ever pushed to, so `.last()`/`.last_mut()` are infallible"
)]
fn wrap_rows(input: &str, cursor_pos: usize, text_width: usize) -> WrapResult {
    let tw = text_width.max(1);
    let chars: Vec<char> = input.chars().collect();
    let total = chars.len();
    let cursor = cursor_pos.min(total);

    let mut rows: Vec<Vec<char>> = vec![Vec::new()];
    let mut cur_w = 0usize; // display width of the current (last) row
    let mut cursor_row = 0usize;
    let mut cursor_col = 0usize;
    let mut cursor_set = false;

    for (i, &ch) in chars.iter().enumerate() {
        if ch == '\n' {
            // Caret just before a hard newline stays at the end of this row.
            if i == cursor {
                cursor_row = rows.len() - 1;
                cursor_col = cur_w;
                cursor_set = true;
            }
            rows.push(Vec::new());
            cur_w = 0;
            continue;
        }
        // Soft-wrap BEFORE placing the char so both the caret's insertion point
        // and the char land on the row the char will actually occupy.
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if cur_w + w > tw && !rows.last().unwrap().is_empty() {
            rows.push(Vec::new());
            cur_w = 0;
        }
        if i == cursor {
            cursor_row = rows.len() - 1;
            cursor_col = cur_w;
            cursor_set = true;
        }
        rows.last_mut().unwrap().push(ch);
        cur_w += w;
    }

    if !cursor_set {
        // Caret at end-of-buffer. If the last row is exactly full the next char
        // would wrap, so show the caret on a fresh row — matches a terminal
        // advancing to the next line when a line fills exactly, and keeps the
        // caret's x inside the area instead of one column past the edge.
        if cur_w >= tw && !rows.last().unwrap().is_empty() {
            rows.push(Vec::new());
            cursor_row = rows.len() - 1;
            cursor_col = 0;
        } else {
            cursor_row = rows.len() - 1;
            cursor_col = cur_w;
        }
    }

    WrapResult {
        rows,
        cursor_row,
        cursor_col,
    }
}

/// Build the styled input lines and return the (col, row) at which the terminal
/// cursor should be drawn, relative to the input area's top-left corner (already
/// shifted past the row prefix). `avail_width` is the full input-area width; the
/// prefix is subtracted internally to get the text budget. The caller applies
/// any vertical scroll when the visual row count exceeds the input area height.
pub(crate) fn build_input_lines(app: &App, avail_width: u16) -> (Vec<Line<'static>>, (u16, u16)) {
    let text_width = avail_width.saturating_sub(PREFIX_WIDTH).max(1) as usize;
    let WrapResult {
        rows,
        cursor_row,
        cursor_col,
    } = wrap_rows(&app.composer.input_buf, app.composer.cursor_pos, text_width);

    let slash_match = slash_token_match(app);

    let lines: Vec<Line<'static>> = rows
        .into_iter()
        .enumerate()
        .map(|(row_idx, row_chars)| {
            let is_first = row_idx == 0;
            let prefix = if is_first {
                crate::glyph::Glyph::Prompt.marker()
            } else {
                "  "
            };
            let mut spans: Vec<Span<'static>> = Vec::new();
            spans.push(Span::styled(
                prefix.to_string(),
                Style::default()
                    .fg(theme().accent)
                    .add_modifier(Modifier::BOLD),
            ));
            // Only the first *visual* row may carry a slash-command verb.
            let verb_len = if is_first { slash_match } else { None };
            push_row_spans(&mut spans, &row_chars, verb_len);
            Line::from(spans)
        })
        .collect();

    let cursor_pos = (PREFIX_WIDTH + cursor_col as u16, cursor_row as u16);
    (lines, cursor_pos)
}

/// Number of *visual* rows the input occupies at `avail_width` — the wrapped
/// row count the chrome layout reserves height for. Shares [`wrap_rows`] with
/// [`build_input_lines`] so the reserved height and the rendered rows can never
/// disagree.
pub(crate) fn visual_row_count(app: &App, avail_width: u16) -> u16 {
    let text_width = avail_width.saturating_sub(PREFIX_WIDTH).max(1) as usize;
    let rows = wrap_rows(&app.composer.input_buf, app.composer.cursor_pos, text_width)
        .rows
        .len();
    u16::try_from(rows).unwrap_or(u16::MAX)
}

/// If the input starts with `/verb` and `verb` matches a known slash
/// command (built-in or capability-contributed), return the character
/// length of `/verb` (i.e. how many leading chars to style). Otherwise
/// `None`. Matches strictly on the complete verb — partial typing
/// produces no highlight, but trailing arguments do not suppress it.
fn slash_token_match(app: &App) -> Option<usize> {
    let buf = &app.composer.input_buf;
    let first = buf.lines().next()?;
    if !first.starts_with('/') {
        return None;
    }
    let verb_end = first.find(char::is_whitespace).unwrap_or(first.len());
    let bare = &first[1..verb_end];
    if bare.is_empty() {
        return None;
    }
    if !slash::is_known_verb(app, bare) {
        return None;
    }
    // verb_end is a byte index but `first` is ASCII up to the verb
    // (slash commands are all ASCII), so byte and char counts agree.
    Some(verb_end)
}

/// Push spans for one input row: the optional `/verb` prefix in
/// the accent bold, then the remaining text in default style.
fn push_row_spans(spans: &mut Vec<Span<'static>>, row_chars: &[char], verb_len: Option<usize>) {
    let verb_style = Style::default()
        .fg(theme().accent)
        .add_modifier(Modifier::BOLD);
    match verb_len {
        Some(n) if n <= row_chars.len() => {
            let (head, tail) = row_chars.split_at(n);
            spans.push(Span::styled(head.iter().collect::<String>(), verb_style));
            if !tail.is_empty() {
                spans.push(Span::raw(tail.iter().collect::<String>()));
            }
        }
        _ => {
            spans.push(Span::raw(row_chars.iter().collect::<String>()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::wrap_rows;

    fn rows(input: &str, cursor: usize, width: usize) -> (Vec<String>, (usize, usize)) {
        let r = wrap_rows(input, cursor, width);
        let strings = r.rows.iter().map(|row| row.iter().collect()).collect();
        (strings, (r.cursor_row, r.cursor_col))
    }

    #[test]
    fn short_line_is_one_row() {
        let (rows, cursor) = rows("hello", 5, 20);
        assert_eq!(rows, vec!["hello"]);
        assert_eq!(cursor, (0, 5));
    }

    #[test]
    fn empty_input_has_one_empty_row() {
        let (rows, cursor) = rows("", 0, 20);
        assert_eq!(rows, vec![""]);
        assert_eq!(cursor, (0, 0));
    }

    #[test]
    fn long_run_soft_wraps_by_width() {
        let (rows, cursor) = rows("aaaaaaaa", 8, 3);
        assert_eq!(rows, vec!["aaa", "aaa", "aa"]);
        // Caret at end of buffer, last row not full.
        assert_eq!(cursor, (2, 2));
    }

    #[test]
    fn hard_newline_still_breaks() {
        let (rows, cursor) = rows("a\nb", 3, 20);
        assert_eq!(rows, vec!["a", "b"]);
        assert_eq!(cursor, (1, 1));
    }

    #[test]
    fn caret_at_soft_wrap_boundary_lands_on_next_row() {
        // Cursor index 3 sits between the two wrapped segments.
        let (rows, cursor) = rows("abcdef", 3, 3);
        assert_eq!(rows, vec!["abc", "def"]);
        assert_eq!(cursor, (1, 0));
    }

    #[test]
    fn exactly_full_line_puts_caret_on_fresh_row() {
        // Filling a row exactly advances the caret to a new, empty visual row —
        // keeps the caret's x inside the area instead of one past the edge.
        let (rows, cursor) = rows("abc", 3, 3);
        assert_eq!(rows, vec!["abc", ""]);
        assert_eq!(cursor, (1, 0));
    }

    #[test]
    fn wide_glyphs_count_as_two_columns() {
        let (rows, _) = rows("你好", 2, 3);
        assert_eq!(rows, vec!["你", "好"]);
    }
}
