//! Typed text drawn: each look's colour, a shell command, chips, plain words, merged runs.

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
    let current_theme = theme();
    let text = "/model @src/a.rs [Image #2] [Pasted text #1 · 9 lines]";
    let styles = styled(text, Some(6));
    assert!(same(
        &styles,
        0..6,
        fg(current_theme.accent).add_modifier(Modifier::BOLD)
    ));
    assert!(same(&styles, 7..16, fg(current_theme.tag_path)));
    assert!(same(&styles, 17..27, fg(current_theme.chip_image)));
    assert!(same(&styles, 28..54, fg(current_theme.chip_paste)));
    assert!(same(&styles, 6..7, plain()));
}

/// A `!cmd` is red on its first line: the `!` and the command word bold,
/// the arguments plain red; a second line is prose again.
#[test]
fn a_shell_command_is_red_with_its_word_bold() {
    let current_theme = theme();
    let styles = styled("  !cargo test -p lulu\nthen fix it", None);
    let err = fg(current_theme.err);
    assert!(same(&styles, 0..2, plain()), "the blank before it");
    assert!(same(&styles, 2..8, err.add_modifier(Modifier::BOLD)));
    assert!(same(&styles, 8..21, err));
    assert!(same(&styles, 22..33, plain()));
}

/// A chip the surface does not hold is plain text: an image whose
/// attachment is gone, a paste chip whose text was edited.
#[test]
fn a_chip_not_held_is_plain() {
    let current_theme = theme();
    let held = |chip: Chip, text: &str| chip == Chip::Image(2) && text == "[Image #2]";
    let styles = styles(&Typed {
        text: "[Image #2] [Image #3] [Pasted text #1 · 9 lines]",
        base: plain(),
        verb_len: None,
        held: &held,
    });
    assert!(same(&styles, 0..10, fg(current_theme.chip_image)));
    assert!(same(&styles, 11..21, plain()));
    assert!(same(&styles, 22..48, plain()));
}

/// The base style is the surface's: the same text reads as `hint` on the
/// queued row and `muted` on the aside card, its chips coloured over it.
#[test]
fn plain_words_take_the_surface_base() {
    let current_theme = theme();
    let styles = styles(&Typed {
        text: "fix [Image #1]",
        base: fg(current_theme.hint),
        verb_len: None,
        held: EVERY_CHIP,
    });
    assert!(same(&styles, 0..4, fg(current_theme.hint)));
    assert!(same(&styles, 4..14, fg(current_theme.chip_image)));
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
