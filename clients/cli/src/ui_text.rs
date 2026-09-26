//! Terminal-cell-aware text measurement and truncation shared by TUI surfaces.

use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub(crate) fn display_width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

/// Truncate text to a terminal-cell budget and mark clipped content with `…`.
pub(crate) fn truncate_to_width(text: &str, max_width: usize) -> String {
    if display_width(text) <= max_width {
        return text.to_string();
    }
    if max_width == 0 {
        return String::new();
    }

    let target = max_width - 1;
    let mut used = 0usize;
    let mut out = String::new();
    for ch in text.chars() {
        let width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + width > target {
            break;
        }
        out.push(ch);
        used += width;
    }
    out.push('…');
    out
}

/// The first non-blank line of `text`, trimmed: the one-line summary of a
/// message that may run to several lines.
pub(crate) fn first_line(text: &str) -> &str {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("")
}

/// Keep the tail of text within a terminal-cell budget, marking a clipped
/// prefix with `…`. This is used by single-line editors so the characters next
/// to the caret remain visible while a long value is being entered.
pub(crate) fn truncate_start_to_width(text: &str, max_width: usize) -> String {
    if display_width(text) <= max_width {
        return text.to_string();
    }
    if max_width == 0 {
        return String::new();
    }

    let target = max_width - 1;
    let mut used = 0usize;
    let mut tail = Vec::new();
    for ch in text.chars().rev() {
        let width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + width > target {
            break;
        }
        tail.push(ch);
        used += width;
    }
    tail.reverse();
    let mut out = String::from("…");
    out.extend(tail);
    out
}

pub(crate) fn line_width(line: &Line<'_>) -> usize {
    line.spans
        .iter()
        .map(|span| display_width(span.content.as_ref()))
        .sum()
}

/// Preserve span styling while fitting a line to a terminal-cell budget.
pub(crate) fn fit_line_to_width(line: Line<'static>, max_width: usize) -> Line<'static> {
    if line_width(&line) <= max_width {
        return line;
    }
    if max_width == 0 {
        return Line::default();
    }

    let line_style = line.style;
    let alignment = line.alignment;
    let target = max_width - 1;
    let mut used = 0usize;
    let mut spans = Vec::new();
    let mut ellipsis_style = line_style;

    'spans: for span in line.spans {
        let mut content = String::new();
        for ch in span.content.chars() {
            let width = UnicodeWidthChar::width(ch).unwrap_or(0);
            if used + width > target {
                ellipsis_style = span.style;
                if !content.is_empty() {
                    spans.push(Span::styled(content, span.style));
                }
                break 'spans;
            }
            content.push(ch);
            used += width;
        }
        ellipsis_style = span.style;
        if !content.is_empty() {
            spans.push(Span::styled(content, span.style));
        }
    }
    spans.push(Span::styled("…", ellipsis_style));
    let fitted = Line::from(spans).style(line_style);
    match alignment {
        Some(alignment) => fitted.alignment(alignment),
        None => fitted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::{Color, Style};

    #[test]
    fn truncation_uses_terminal_cells_for_wide_glyphs() {
        assert_eq!(truncate_to_width("ab你好", 5), "ab你…");
        assert_eq!(display_width(&truncate_to_width("ab你好", 5)), 5);
    }

    #[test]
    fn tail_truncation_keeps_text_next_to_the_caret() {
        assert_eq!(truncate_start_to_width("ab你好cd", 6), "…好cd");
        assert_eq!(display_width(&truncate_start_to_width("ab你好cd", 6)), 5);
        assert_eq!(truncate_start_to_width("abcdef", 1), "…");
        assert_eq!(truncate_start_to_width("abcdef", 0), "");
    }

    #[test]
    fn line_truncation_preserves_the_active_span_style() {
        let line = Line::from(vec![
            Span::raw("abc"),
            Span::styled("def", Style::default().fg(Color::Red)),
        ]);
        let fitted = fit_line_to_width(line, 5);
        assert_eq!(line_width(&fitted), 5);
        assert_eq!(
            fitted.spans.last().and_then(|span| span.style.fg),
            Some(Color::Red)
        );
    }
}
