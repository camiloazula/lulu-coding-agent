//! The input box (design spec §9.1): a rounded border in `line` (`hint` while
//! the input has the keyboard; `line` again while a list under it takes the
//! moves, though typing still lands here), the `❯ ` prompt on the first row
//! and a two-column indent on continuation rows, the placeholder when empty,
//! a known `/command` in accent bold and an `@path` in accent. While a
//! question is open the box is disabled: its own placeholder, all in `hint`.
//!
//! The text is laid out here and the (col, row) of the caret returned, so the
//! caller places the terminal's own cursor with `Frame::set_cursor_position`
//! rather than drawing one.

use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};
use unicode_width::UnicodeWidthChar;

use crate::app::App;
use crate::slash;
use crate::theme::theme;
use crate::tui::focus::Focus;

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
    /// The command list or the file picker is open under it: typing still
    /// lands here (the text in its colours, the caret shown), but the list
    /// has the keyboard, so the border is `line`.
    Typing,
    /// A sheet has the keyboard: border in `line`, the text in `hint`.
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

    /// The style of the box's border: `hint` only while the box has the
    /// keyboard.
    pub(crate) fn border(self) -> Style {
        Style::default().fg(theme().border(self == Self::Focused))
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
        char_styles(
            &app.composer.input_buf,
            slash_token_match(app),
            &app.paste_chip_ranges(&app.composer.input_buf.chars().collect::<Vec<_>>()),
            Style::default().fg(theme().text),
        )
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
            push_row_spans(
                &mut spans,
                &row_chars,
                &styles[start..start + row_chars.len()],
            );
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

/// The style of each char of `input`: the known `/verb` (its first
/// `verb_len` chars) in accent bold, each `@path` in accent, each held
/// paste's chip (`chips`, char ranges) in accent, the rest `text`.
/// An `@path` is an `@` at the start of a word with at least one more char
/// before the next blank, so an address like `a@b.c` stays plain.
fn char_styles(
    input: &str,
    verb_len: Option<usize>,
    chips: &[std::ops::Range<usize>],
    text: Style,
) -> Vec<Style> {
    let chars: Vec<char> = input.chars().collect();
    let mut styles = vec![text; chars.len()];
    let accent = Style::default().fg(theme().accent);
    let mut at = 0;
    while at < chars.len() {
        let word_start = at == 0 || chars[at - 1].is_whitespace();
        let has_path = chars.get(at + 1).is_some_and(|ch| !ch.is_whitespace());
        if chars[at] == '@' && word_start && has_path {
            let end = chars[at..]
                .iter()
                .position(|ch| ch.is_whitespace())
                .map_or(chars.len(), |len| at + len);
            styles[at..end].fill(accent);
            at = end;
        } else {
            at += 1;
        }
    }
    for chip in chips {
        styles[chip.start.min(chars.len())..chip.end.min(chars.len())].fill(accent);
    }
    let verb = verb_len.unwrap_or(0).min(chars.len());
    styles[..verb].fill(accent.add_modifier(Modifier::BOLD));
    styles
}

/// Push one row's chars as spans, one span per run of the same style.
fn push_row_spans(spans: &mut Vec<Span<'static>>, row_chars: &[char], styles: &[Style]) {
    let mut start = 0;
    while start < row_chars.len() {
        let style = styles[start];
        let end = styles[start..]
            .iter()
            .position(|other| *other != style)
            .map_or(row_chars.len(), |len| start + len);
        spans.push(Span::styled(
            row_chars[start..end].iter().collect::<String>(),
            style,
        ));
        start = end;
    }
}

#[cfg(test)]
mod tests {
    use super::{char_styles, wrap_rows};
    use ratatui::style::{Modifier, Style};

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

    /// An `@path` starts a word and has a path after the `@`; an address or a
    /// bare `@` stays plain, and the known verb is bold.
    #[test]
    fn at_paths_and_the_verb_take_their_styles() {
        let text = Style::default();
        let accent = Style::default().fg(crate::theme::theme().accent);
        let styles = char_styles("/model x @src/a.rs a@b.c @", Some(6), &[], text);
        let styled = |range: std::ops::Range<usize>| &styles[range];
        assert!(styled(0..6)
            .iter()
            .all(|style| *style == accent.add_modifier(Modifier::BOLD)));
        assert!(styled(6..9).iter().all(|style| *style == text));
        assert!(styled(9..18).iter().all(|style| *style == accent));
        assert_eq!(styles[18], text);
        assert!(styled(19..26).iter().all(|style| *style == text));
    }

    /// A held paste's chip is accent, the words around it are not.
    #[test]
    fn a_paste_chip_is_accent() {
        let text = Style::default();
        let accent = Style::default().fg(crate::theme::theme().accent);
        let input = "see [Pasted text #1 · 9 lines] now";
        let chip = 4..30;
        let styles = char_styles(input, None, std::slice::from_ref(&chip), text);
        assert!(styles[chip.clone()].iter().all(|style| *style == accent));
        assert!(styles[..chip.start].iter().all(|style| *style == text));
        assert!(styles[chip.end..].iter().all(|style| *style == text));
        assert_eq!(input.chars().nth(chip.end - 1), Some(']'));
    }
}
