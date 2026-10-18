//! Word-level emphasis inside a changed line pair (design spec §9.7): the
//! bytes that changed (`agent::turn::diff::changed`) get `diff_del_word` /
//! `diff_add_word` on top of the row's tint.

use std::ops::Range;

use ratatui::style::Color;
use ratatui::text::Span;

/// `spans` (one line's text, in order) with the bytes in `ranges` on `bg`.
/// Styles are kept; a span is split where a range starts or ends.
pub(super) fn emphasize(
    spans: Vec<Span<'static>>,
    ranges: &[Range<usize>],
    bg: Color,
) -> Vec<Span<'static>> {
    if ranges.is_empty() || bg == Color::Reset {
        return spans;
    }
    let inside = |at: usize| ranges.iter().any(|range| range.contains(&at));
    let mut out = Vec::with_capacity(spans.len() + 2 * ranges.len());
    let mut offset = 0;
    for span in spans {
        let text = span.content.as_ref();
        let mut piece_start = 0;
        let mut piece_inside = inside(offset);
        for (at, _) in text.char_indices().skip(1) {
            let now = inside(offset + at);
            if now != piece_inside {
                out.push(piece(&span, &text[piece_start..at], piece_inside, bg));
                piece_start = at;
                piece_inside = now;
            }
        }
        if piece_start < text.len() {
            out.push(piece(&span, &text[piece_start..], piece_inside, bg));
        }
        offset += text.len();
    }
    out
}

fn piece(span: &Span<'static>, text: &str, emphasized: bool, bg: Color) -> Span<'static> {
    let style = if emphasized {
        span.style.bg(bg)
    } else {
        span.style
    };
    Span::styled(text.to_string(), style)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emphasis_splits_spans_and_keeps_their_style() {
        use ratatui::style::Style;
        let bold = Style::default().add_modifier(ratatui::style::Modifier::BOLD);
        let spans = vec![Span::styled("from_secs(", bold), Span::raw("30);")];
        let out = emphasize(spans, std::slice::from_ref(&(10..12)), Color::Blue);
        let texts: Vec<(&str, Option<Color>)> = out
            .iter()
            .map(|span| (span.content.as_ref(), span.style.bg))
            .collect();
        assert_eq!(
            texts,
            [
                ("from_secs(", None),
                ("30", Some(Color::Blue)),
                (");", None)
            ]
        );
        assert_eq!(out[0].style, bold);
        // No colour to paint (`NO_COLOR`): the spans come back as they were.
        let plain = vec![Span::raw("30")];
        assert_eq!(
            emphasize(plain.clone(), std::slice::from_ref(&(0..2)), Color::Reset),
            plain
        );
    }
}
