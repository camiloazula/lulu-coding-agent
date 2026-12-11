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
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use std::ops::Range;

    use super::*;

    fn plain() -> Style {
        Style::default()
    }

    fn fg(colour: ratatui::style::Color) -> Style {
        Style::default().fg(colour)
    }

    fn styled(text: &str, verb_len: Option<usize>) -> Vec<Style> {
        styles(&Typed {
            text,
            base: plain(),
            verb_len,
            held: EVERY_CHIP,
        })
    }

    fn same(styles: &[Style], range: Range<usize>, style: Style) -> bool {
        styles[range].iter().all(|other| *other == style)
    }

    /// Each kind of typed text takes its token; what is what is
    /// `agent::typed`'s, pinned there.
    #[test]
    fn every_look_takes_its_colour() {
        let t = theme();
        let text = "/model @src/a.rs [Image #2] [Pasted text #1 · 9 lines]";
        let styles = styled(text, Some(6));
        assert!(same(
            &styles,
            0..6,
            fg(t.accent).add_modifier(Modifier::BOLD)
        ));
        assert!(same(&styles, 7..16, fg(t.tag_path)));
        assert!(same(&styles, 17..27, fg(t.chip_image)));
        assert!(same(&styles, 28..54, fg(t.chip_paste)));
        assert!(same(&styles, 6..7, plain()));
    }

    /// A `!cmd` is red on its first line: the `!` and the command word bold,
    /// the arguments plain red; a second line is prose again.
    #[test]
    fn a_shell_command_is_red_with_its_word_bold() {
        let t = theme();
        let styles = styled("  !cargo test -p lulu\nthen fix it", None);
        let err = fg(t.err);
        assert!(same(&styles, 0..2, plain()), "the blank before it");
        assert!(same(&styles, 2..8, err.add_modifier(Modifier::BOLD)));
        assert!(same(&styles, 8..21, err));
        assert!(same(&styles, 22..33, plain()));
    }

    /// A chip the surface does not hold is plain text: an image whose
    /// attachment is gone, a paste chip whose text was edited.
    #[test]
    fn a_chip_not_held_is_plain() {
        let t = theme();
        let held = |chip: Chip, text: &str| chip == Chip::Image(2) && text == "[Image #2]";
        let styles = styles(&Typed {
            text: "[Image #2] [Image #3] [Pasted text #1 · 9 lines]",
            base: plain(),
            verb_len: None,
            held: &held,
        });
        assert!(same(&styles, 0..10, fg(t.chip_image)));
        assert!(same(&styles, 11..21, plain()));
        assert!(same(&styles, 22..48, plain()));
    }

    /// The base style is the surface's: the same text reads as `hint` on the
    /// queued row and `muted` on the aside card, its chips coloured over it.
    #[test]
    fn plain_words_take_the_surface_base() {
        let t = theme();
        let styles = styles(&Typed {
            text: "fix [Image #1]",
            base: fg(t.hint),
            verb_len: None,
            held: EVERY_CHIP,
        });
        assert!(same(&styles, 0..4, fg(t.hint)));
        assert!(same(&styles, 4..14, fg(t.chip_image)));
    }

    /// Spans merge runs of one style and keep every char.
    #[test]
    fn spans_merge_runs() {
        let row: Vec<char> = "ab@c".chars().collect();
        let styles = styled("ab@c", None);
        let spans = spans(&row, &styles);
        let text: String = spans.iter().map(|span| span.content.as_ref()).collect();
        assert_eq!(text, "ab@c");
        assert_eq!(spans.len(), 1, "an address is one plain run");
    }
}
