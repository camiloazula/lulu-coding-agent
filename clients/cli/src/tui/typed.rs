//! Typed text, drawn the same wherever it is shown (design spec §9.1): the
//! input, your message in scrollback (§9.4), the queued row (§7) and the
//! aside card's question (§9.17). A known `/command` is `accent` bold, a
//! `!cmd` is `err` (the `!` and the command word bold), an `@path` is
//! `tag_path`, an `[Image #N]` chip `chip_image` and a `[Pasted text #N · …]`
//! chip `chip_paste`; the rest is the surface's own base style.

use std::ops::Range;

use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use crate::app::paste;
use crate::app::App;
use crate::slash;
use crate::theme::theme;

/// A chip in typed text: what it stands for and its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Chip {
    /// `[Image #N]`, a dropped image.
    Image(usize),
    /// `[Pasted text #N · …]`, a long paste (`app::paste`).
    Paste(usize),
}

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

/// Every chip counts as held: for text already sent.
pub(crate) const EVERY_CHIP: &dyn Fn(Chip, &str) -> bool = &|_, _| true;

/// The chars of the known `/command` `text` starts with, `None` when it
/// starts with none. Matches the complete verb only: partial typing has no
/// highlight, trailing arguments do not suppress it, and a chip glued to the
/// verb (`/compact[Pasted…`) is no verb at all.
pub(crate) fn known_verb_len(app: &App, text: &str) -> Option<usize> {
    let first = text.lines().next()?;
    if !first.starts_with('/') {
        return None;
    }
    let verb_end = first.find(char::is_whitespace).unwrap_or(first.len());
    let bare = &first[1..verb_end];
    if bare.is_empty() || !slash::is_known_verb(app, bare) {
        return None;
    }
    // Slash commands are all ASCII, so byte and char counts agree.
    Some(verb_end)
}

/// The style of each char of `typed.text`.
pub(crate) fn styles(typed: &Typed<'_>) -> Vec<Style> {
    let chars: Vec<char> = typed.text.chars().collect();
    let mut styles = vec![typed.base; chars.len()];
    let t = theme();
    if let Some(shell) = shell_ranges(&chars) {
        let err = Style::default().fg(t.err);
        styles[shell.command.clone()].fill(err);
        styles[shell.word].fill(err.add_modifier(Modifier::BOLD));
    }
    for path in path_ranges(&chars) {
        styles[path].fill(Style::default().fg(t.tag_path));
    }
    for (range, id) in image_chip_ranges(&chars) {
        let text: String = chars[range.clone()].iter().collect();
        if (typed.held)(Chip::Image(id), &text) {
            styles[range].fill(Style::default().fg(t.chip_image));
        }
    }
    for (range, id) in paste::chip_ranges(&chars) {
        let text: String = chars[range.clone()].iter().collect();
        if (typed.held)(Chip::Paste(id), &text) {
            styles[range].fill(Style::default().fg(t.chip_paste));
        }
    }
    let verb = typed.verb_len.unwrap_or(0).min(chars.len());
    styles[..verb].fill(Style::default().fg(t.accent).add_modifier(Modifier::BOLD));
    styles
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

/// A `!cmd`: the whole command on the first line, and the `!` with the
/// command word.
struct Shell {
    command: Range<usize>,
    word: Range<usize>,
}

/// The `!cmd` `chars` start with (after any blank), or `None`.
fn shell_ranges(chars: &[char]) -> Option<Shell> {
    let bang = chars.iter().position(|ch| !ch.is_whitespace())?;
    if chars[bang] != '!' {
        return None;
    }
    let line_end = chars[bang..]
        .iter()
        .position(|ch| *ch == '\n')
        .map_or(chars.len(), |len| bang + len);
    let word_end = chars[bang..line_end]
        .iter()
        .position(|ch| ch.is_whitespace())
        .map_or(line_end, |len| bang + len);
    Some(Shell {
        command: bang..line_end,
        word: bang..word_end,
    })
}

/// Each `@path`: an `@` at the start of a word with at least one more char
/// before the next blank, so an address like `a@b.c` stays plain.
fn path_ranges(chars: &[char]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let word_start = at == 0 || chars[at - 1].is_whitespace();
        let has_path = chars.get(at + 1).is_some_and(|ch| !ch.is_whitespace());
        if chars[at] == '@' && word_start && has_path {
            let end = chars[at..]
                .iter()
                .position(|ch| ch.is_whitespace())
                .map_or(chars.len(), |len| at + len);
            found.push(at..end);
            at = end;
        } else {
            at += 1;
        }
    }
    found
}

/// Each `[Image #N]` chip (`app::Attachment::chip`) in `chars`, with its id.
fn image_chip_ranges(chars: &[char]) -> Vec<(Range<usize>, usize)> {
    let prefix: Vec<char> = "[Image #".chars().collect();
    let mut found = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        if !chars[at..].starts_with(&prefix) {
            at += 1;
            continue;
        }
        let digits_from = at + prefix.len();
        let digits = chars[digits_from..]
            .iter()
            .take_while(|ch| ch.is_ascii_digit())
            .count();
        let close = digits_from + digits;
        let id = chars[digits_from..close]
            .iter()
            .collect::<String>()
            .parse::<usize>();
        match id {
            Ok(id) if chars.get(close) == Some(&']') => {
                found.push((at..close + 1, id));
                at = close + 1;
            }
            _ => at += 1,
        }
    }
    found
}

#[cfg(test)]
mod tests {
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

    /// An `@path` starts a word and has a path after the `@`; an address or a
    /// bare `@` stays plain, and the known verb is bold accent.
    #[test]
    fn at_paths_and_the_verb_take_their_styles() {
        let t = theme();
        let styles = styled("/model x @src/a.rs a@b.c @", Some(6));
        assert!(same(
            &styles,
            0..6,
            fg(t.accent).add_modifier(Modifier::BOLD)
        ));
        assert!(same(&styles, 6..9, plain()));
        assert!(same(&styles, 9..18, fg(t.tag_path)));
        assert!(same(&styles, 18..26, plain()));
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
        assert!(same(&styled("not !cmd", None), 0..8, plain()));
    }

    /// Each chip has its own colour, and a chip in a `!cmd` keeps it.
    #[test]
    fn each_chip_kind_has_its_colour() {
        let t = theme();
        let text = "see [Image #2] and [Pasted text #1 · 9 lines]";
        let styles = styled(text, None);
        assert!(same(&styles, 4..14, fg(t.chip_image)));
        assert!(same(&styles, 19..45, fg(t.chip_paste)));
        assert!(same(&styles, 14..19, plain()));
        let in_shell = styled("!cat [Pasted text #1 · 9 lines]", None);
        assert!(same(
            &in_shell,
            0..4,
            fg(t.err).add_modifier(Modifier::BOLD)
        ));
        assert!(same(&in_shell, 5..31, fg(t.chip_paste)));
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

    #[test]
    fn text_that_only_looks_like_an_image_chip_is_not_one() {
        for not_a_chip in [
            "[Image #]",
            "[Image #1",
            "[Image #x]",
            "Image #1]",
            "[image #1]",
        ] {
            let chars: Vec<char> = not_a_chip.chars().collect();
            assert!(image_chip_ranges(&chars).is_empty(), "{not_a_chip:?}");
        }
        let chars: Vec<char> = "[Image #10][Image #2]".chars().collect();
        let found = image_chip_ranges(&chars);
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].0.clone(), found[0].1), (0..11, 10));
        assert_eq!((found[1].0.clone(), found[1].1), (11..21, 2));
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
