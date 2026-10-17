//! Terminal-cell-aware text measurement and truncation shared by TUI surfaces.

use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthChar;

pub(crate) use agent::text::{display_width, truncate_start_to_width, truncate_to_width};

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
