//! Typed text, drawn the same wherever it is shown (design spec §9.1): the
//! input, your message in scrollback (§9.4), the queued row (§7) and the
//! aside card's question (§9.17). What each char is — a known `/command`, a
//! `!cmd`, an `@path`, an `[Image #N]` or `[Pasted text #N · …]` chip — is
//! `agent::typed`'s, the same in every frontend; this gives each its colour:
//! a command `accent` bold, a `!cmd` `err` (the `!` and the command word
//! bold), an `@path` `tag_path`, an image chip `chip_image`, a paste chip
//! `chip_paste`; the rest is the surface's own base style.

use agent::typed::{self, Look};
pub(crate) use agent::typed::{Chip, EVERY_CHIP};
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use crate::app::App;
use crate::slash;
use crate::theme::theme;

/// Typed text and what its surface knows about it.
pub(crate) struct Typed<'a> {
    pub(crate) text: &'a str,
    /// The surface's style for plain words: `text` in the input and your
    /// message, `hint` on the queued row, `muted` on the aside card.
    pub(crate) base: Style,
    /// The chars of the known `/command` at the start, `None` when it starts
    /// with none ([`known_verb_len`]).
    pub(crate) verb_len: Option<usize>,
    /// Whether a chip stands for content held: in the input only a held chip
    /// is coloured ([`App::holds_chip`]); once sent, every chip is
    /// ([`EVERY_CHIP`]), since the composer that held it is gone.
    pub(crate) held: &'a dyn Fn(Chip, &str) -> bool,
}

/// The chars of the known `/command` `text` starts with, `None` when it
/// starts with none (`agent::typed::known_verb_len`, with the TUI's commands).
pub(crate) fn known_verb_len(app: &App, text: &str) -> Option<usize> {
    typed::known_verb_len(text, |verb| slash::is_known_verb(app, verb))
}

/// The style of each char of `typed.text`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn styles(typed: &Typed<'_>) -> Vec<Style> {
    let t = theme();
    typed::looks(&typed::Typed {
        text: typed.text,
        verb_len: typed.verb_len,
        held: typed.held,
    })
    .into_iter()
    .map(|look| match look {
        Look::Plain => typed.base,
        Look::Verb => Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
        Look::Shell => Style::default().fg(t.err),
        Look::ShellWord => Style::default().fg(t.err).add_modifier(Modifier::BOLD),
        Look::Path => Style::default().fg(t.tag_path),
        Look::ImageChip => Style::default().fg(t.chip_image),
        Look::PasteChip => Style::default().fg(t.chip_paste),
    })
    .collect()
}

/// One row's chars as spans, one span per run of the same style.
pub(crate) fn spans(row: &[char], styles: &[Style]) -> Vec<Span<'static>> {
    let mut out = Vec::new();
    let mut start = 0;
    while start < row.len() {
        let style = styles[start];
        let end = styles[start..]
            .iter()
            .position(|other| *other != style)
            .map_or(row.len(), |len| start + len);
        out.push(Span::styled(
            row[start..end].iter().collect::<String>(),
            style,
        ));
        start = end;
    }
    out
}

#[cfg(test)]
mod tests;
