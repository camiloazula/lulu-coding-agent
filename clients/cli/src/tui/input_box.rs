//! The input box (design spec §9.1): a rounded border in `line` (`hint` while
//! the input has the keyboard; `line` again while a list under it takes the
//! moves, though typing still lands here), the `❯ ` prompt on the first row
//! and a two-column indent on continuation rows, the placeholder when empty,
//! typed text in its colours (`tui::typed`: a `/command`, a `!cmd`, an `@path`
//! and each chip). While a
//! question is open the box is disabled: its own placeholder, all in `hint`.
//!
//! The text is laid out here and the (col, row) of the caret returned, so the
//! caller places the terminal's own cursor with `Frame::set_cursor_position`
//! rather than drawing one.

use ratatui::{
    style::Style,
    text::{Line, Span},
};
use unicode_width::UnicodeWidthChar;

use crate::app::App;
use crate::theme::theme;
use crate::tui::focus::Focus;
use crate::tui::typed;

/// Width of the row prefix (`❯ ` or `  `). The cursor's x offset
/// includes this — `cursor_x = PREFIX_WIDTH + cursor_col`.
const PREFIX_WIDTH: u16 = 2;

/// Columns the box takes on each side of its text: the border and one
/// column of padding, so the prompt sits in the content column (§7).
pub(crate) const BOX_SIDE: u16 = 2;

/// What the empty input says while it has the keyboard.
const PLACEHOLDER: &str = "Ask Lulu anything";

/// What the input says while a question waits on an answer.
const DISABLED_PLACEHOLDER: &str = "Answer the question above to continue";

/// Who has the keyboard, as the input box shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InputLook {
    /// The input has the keyboard: border in `hint`, the text in its
    /// colours, the caret shown.
    Focused,
    /// The command list or the file picker is open inside it, in the status
    /// row's place: typing still lands here (the text in its colours, the
    /// caret shown) and the moves act on the list. Border in `hint`.
    Typing,
    /// A sheet has the keyboard, open inside the box in the status row's
    /// place: border in `hint`, the text in `hint`.
    Unfocused,
    /// A question is open: border in `line`, the disabled placeholder, all
    /// in `hint`.
    Disabled,
}

impl InputLook {
    /// The look for the box holding the keyboard.
    pub(crate) fn of(app: &App) -> Self {
        match Focus::of(app) {
            Focus::Input => Self::Focused,
            Focus::List => Self::Typing,
            Focus::Question => Self::Disabled,
            Focus::Sheet | Focus::Detail => Self::Unfocused,
        }
    }

    /// Whether typing lands in the box: its text in its colours and the
    /// terminal's caret in it.
    pub(crate) const fn takes_typing(self) -> bool {
        matches!(self, Self::Focused | Self::Typing)
    }

    /// The style of the box's border: `hint` while the box, or a list open
    /// inside it in the status row's place, has the keyboard; `line` while a
    /// question has it.
    pub(crate) fn border(self) -> Style {
        Style::default().fg(theme().border(self != Self::Disabled))
    }
}

/// The text columns inside a box `width` cells wide, after the border, the
/// padding and the prompt.
fn text_width(width: u16) -> usize {
    width.saturating_sub(2 * BOX_SIDE + PREFIX_WIDTH).max(1) as usize
}

/// One visual (post-wrap) layout of the input buffer: the rows to render plus
/// the caret's position within them, all in *visual* coordinates (soft-wrap and
/// hard `\n` already applied). Pure data so [`wrap_rows`] can be unit-tested
/// without an `App`.
struct WrapResult {
    /// Visual rows, each already ≤ `text_width` display columns; ≥ 1 row.
    rows: Vec<Vec<char>>,
    /// The char index in the input where each row starts, one per row.
    starts: Vec<usize>,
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
#[expect(
    clippy::unwrap_used,
    reason = "`rows` is seeded with one element and only ever pushed to, so `.last()`/`.last_mut()` are infallible"
)]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn wrap_rows(input: &str, cursor_pos: usize, text_width: usize) -> WrapResult {
    let tw = text_width.max(1);
    let chars: Vec<char> = input.chars().collect();
    let total = chars.len();
    let cursor = cursor_pos.min(total);

    let mut rows: Vec<Vec<char>> = vec![Vec::new()];
    let mut starts: Vec<usize> = vec![0];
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
            starts.push(i + 1);
            cur_w = 0;
            continue;
        }
        // Soft-wrap BEFORE placing the char so both the caret's insertion point
        // and the char land on the row the char will actually occupy.
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if cur_w + w > tw && !rows.last().unwrap().is_empty() {
            rows.push(Vec::new());
            starts.push(i);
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
            starts.push(total);
            cursor_row = rows.len() - 1;
            cursor_col = 0;
        } else {
            cursor_row = rows.len() - 1;
            cursor_col = cur_w;
        }
    }

    WrapResult {
        rows,
        starts,
        cursor_row,
        cursor_col,
    }
}

/// Build the styled rows of the input box's text and return the (col, row) at
/// which the terminal cursor should be drawn, relative to the text area's
/// top-left corner (already shifted past the row prefix). `width` is the whole
/// box's width; the border, padding and prefix are subtracted here. The caller
/// applies any vertical scroll when the visual row count exceeds the area.
pub(crate) fn build_input_lines(app: &App, width: u16) -> (Vec<Line<'static>>, (u16, u16)) {
    let text_width = text_width(width);
    let WrapResult {
        rows,
        starts,
        cursor_row,
        cursor_col,
    } = wrap_rows(&app.composer.input_buf, app.composer.cursor_pos, text_width);
    let look = InputLook::of(app);
    let hint = Style::default().fg(theme().hint);
    let prompt_style = if look.takes_typing() {
        Style::default().fg(theme().accent)
    } else {
        hint
    };

    if app.composer.input_buf.is_empty() {
        // The focused placeholder leaves the caret's cell free before it.
        let placeholder = match look {
            InputLook::Focused | InputLook::Typing => format!(" {PLACEHOLDER}"),
            InputLook::Unfocused => String::new(),
            InputLook::Disabled => DISABLED_PLACEHOLDER.to_string(),
        };
        let line = Line::from(vec![
            Span::styled(crate::glyph::Glyph::Prompt.marker(), prompt_style),
            Span::styled(
                crate::ui_text::truncate_to_width(&placeholder, text_width),
                hint,
            ),
        ]);
        return (vec![line], (PREFIX_WIDTH, 0));
    }

    let styles = if look.takes_typing() {
        typed::styles(&typed::Typed {
            text: &app.composer.input_buf,
            base: Style::default().fg(theme().text),
            verb_len: typed::known_verb_len(app, &app.composer.input_buf),
            held: &|chip, text| app.holds_chip(chip, text),
        })
    } else {
        vec![hint; app.composer.input_buf.chars().count()]
    };
    let lines: Vec<Line<'static>> = rows
        .into_iter()
        .zip(starts)
        .enumerate()
        .map(|(row_idx, (row_chars, start))| {
            let prefix = if row_idx == 0 {
                crate::glyph::Glyph::Prompt.marker()
            } else {
                "  ".to_string()
            };
            let mut spans = vec![Span::styled(prefix, prompt_style)];
            spans.extend(typed::spans(
                &row_chars,
                &styles[start..start + row_chars.len()],
            ));
            Line::from(spans)
        })
        .collect();

    let cursor_pos = (PREFIX_WIDTH + cursor_col as u16, cursor_row as u16);
    (lines, cursor_pos)
}

/// Number of *visual* rows the input's text occupies in a box `width` wide —
/// the wrapped row count the chrome layout reserves height for. Shares
/// [`wrap_rows`] with [`build_input_lines`] so the reserved height and the
/// rendered rows can never disagree.
pub(crate) fn visual_row_count(app: &App, width: u16) -> u16 {
    let rows = wrap_rows(
        &app.composer.input_buf,
        app.composer.cursor_pos,
        text_width(width),
    )
    .rows
    .len();
    u16::try_from(rows).unwrap_or(u16::MAX)
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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

    /// Each row knows where it starts in the input, across soft wraps, hard
    /// newlines and the fresh row after an exactly full one.
    #[test]
    fn each_row_starts_at_its_first_char() {
        assert_eq!(wrap_rows("abcdef", 6, 3).starts, vec![0, 3, 6]);
        assert_eq!(wrap_rows("ab\ncd", 5, 20).starts, vec![0, 3]);
        assert_eq!(wrap_rows("", 0, 20).starts, vec![0]);
    }
}
