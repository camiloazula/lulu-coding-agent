//! A hint row drawn from bindings: a hint's spans, and which hints fit the width.

use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

use super::Binding;
use crate::theme::theme;

/// `keys words` in the hint style: the keys (or a `/command`) in `text`
/// bold, the words in `hint`.
pub(crate) fn hint_pair(keys: String, words: &str) -> [Span<'static>; 3] {
    [
        Span::styled(
            keys,
            Style::default()
                .fg(theme().text)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(words.to_string(), Style::default().fg(theme().hint)),
    ]
}

/// One hint: the keys in `text` bold, the words in `hint`.
pub(crate) fn hint_spans(binding: Binding) -> [Span<'static>; 3] {
    hint_pair(binding.label(), binding.action.words())
}

/// The one hint-row renderer (§9.2): `key action` pairs separated by
/// `  ·  `. When the row is too wide the last hint (the way out) stays, then
/// the first, then as many of the others as fit, in order.
pub(crate) fn hint_line(bindings: &[Binding], width: usize) -> Line<'static> {
    let mut spans = Vec::new();
    for (position, at) in hint_visible(bindings, width).into_iter().enumerate() {
        if position > 0 {
            spans.push(Span::styled(
                crate::format::HINT_SEPARATOR,
                Style::default().fg(theme().hint),
            ));
        }
        spans.extend(hint_spans(bindings[at]));
    }
    crate::ui_text::fit_line_to_width(Line::from(spans), width)
}

/// The indexes of the `bindings` a hint row `width` cells wide draws.
fn hint_visible(bindings: &[Binding], width: usize) -> Vec<usize> {
    let separator = crate::ui_text::display_width(crate::format::HINT_SEPARATOR);
    let hint_width = |binding: &Binding| {
        crate::ui_text::display_width(&binding.label())
            + 1
            + crate::ui_text::display_width(binding.action.words())
    };
    let total = bindings.iter().map(hint_width).sum::<usize>()
        + bindings.len().saturating_sub(1) * separator;
    if total <= width || bindings.len() <= 1 {
        (0..bindings.len()).collect()
    } else {
        let last = bindings.len() - 1;
        let mut shown = vec![last];
        let mut used = hint_width(&bindings[last]);
        if hint_width(&bindings[0]) + separator + used <= width {
            shown.insert(0, 0);
            used += separator + hint_width(&bindings[0]);
        }
        for (at, binding) in bindings.iter().enumerate().take(last).skip(1) {
            let extra = separator + hint_width(binding);
            if used + extra <= width {
                shown.insert(shown.len() - 1, at);
                used += extra;
            }
        }
        shown
    }
}
