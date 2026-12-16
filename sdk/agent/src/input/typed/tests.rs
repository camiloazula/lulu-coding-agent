//! Typed text classified: paths, the verb, a shell command, chips and their looks.

use super::*;

fn looked(text: &str, verb_len: Option<usize>) -> Vec<Look> {
    looks(&Typed {
        text,
        verb_len,
        held: EVERY_CHIP,
    })
}

fn all(looks: &[Look], range: Range<usize>, look: Look) -> bool {
    looks[range].iter().all(|other| *other == look)
}

/// An `@path` starts a word and has a path after the `@`; an address or a
/// bare `@` stays plain, and the known verb is the verb.
#[test]
fn at_paths_and_the_verb_take_their_looks() {
    let looks = looked("/model x @src/a.rs a@b.c @", Some(6));
    assert!(all(&looks, 0..6, Look::Verb));
    assert!(all(&looks, 6..9, Look::Plain));
    assert!(all(&looks, 9..18, Look::Path));
    assert!(all(&looks, 18..26, Look::Plain));
}

/// A path with escaped spaces is one path, to its end, as the loader reads
/// it: the colour covers `@notes/plan\ notes.md`, not up to its first space.
#[test]
fn an_escaped_space_stays_in_the_path() {
    let text = "see @notes/plan\\ notes.md now @a\\";
    let looks = looked(text, None);
    assert!(all(&looks, 4..25, Look::Path), "{looks:?}");
    assert!(all(&looks, 25..30, Look::Plain));
    assert!(
        all(&looks, 30..33, Look::Path),
        "a trailing backslash ends it"
    );
}

/// A `!cmd` is a shell command on its first line: the `!` and the command
/// word are the word, the arguments plain shell; a second line is prose.
#[test]
fn a_shell_command_has_its_word() {
    let looks = looked("  !cargo test -p lulu\nthen fix it", None);
    assert!(all(&looks, 0..2, Look::Plain), "the blank before it");
    assert!(all(&looks, 2..8, Look::ShellWord));
    assert!(all(&looks, 8..21, Look::Shell));
    assert!(all(&looks, 22..33, Look::Plain));
    assert!(all(&looked("not !cmd", None), 0..8, Look::Plain));
}

/// Each chip has its own look, and a chip in a `!cmd` keeps it.
#[test]
fn each_chip_kind_has_its_look() {
    let looks = looked("see [Image #2] and [Pasted text #1 · 9 lines]", None);
    assert!(all(&looks, 4..14, Look::ImageChip));
    assert!(all(&looks, 19..45, Look::PasteChip));
    assert!(all(&looks, 14..19, Look::Plain));
    let in_shell = looked("!cat [Pasted text #1 · 9 lines]", None);
    assert!(all(&in_shell, 0..4, Look::ShellWord));
    assert!(all(&in_shell, 5..31, Look::PasteChip));
}

/// A chip the surface does not hold is plain text: an image whose
/// attachment is gone, a paste chip whose text was edited.
#[test]
fn a_chip_not_held_is_plain() {
    let held = |chip: Chip, text: &str| chip == Chip::Image(2) && text == "[Image #2]";
    let looks = looks(&Typed {
        text: "[Image #2] [Image #3] [Pasted text #1 · 9 lines]",
        verb_len: None,
        held: &held,
    });
    assert!(all(&looks, 0..10, Look::ImageChip));
    assert!(all(&looks, 11..21, Look::Plain));
    assert!(all(&looks, 22..48, Look::Plain));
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
    assert_eq!(image_chip(7), "[Image #7]");
}

/// The verb is the complete first word only, and only when the caller
/// knows it; a chip glued to it is no verb.
#[test]
fn the_verb_is_the_complete_known_first_word() {
    let known = |verb: &str| verb == "compact";
    assert_eq!(known_verb_len("/compact now", known), Some(8));
    assert_eq!(known_verb_len("/compact", known), Some(8));
    assert_eq!(known_verb_len("/comp", known), None);
    assert_eq!(
        known_verb_len("/compact[Pasted text #1 · 9 lines]", known),
        None
    );
    assert_eq!(known_verb_len("compact", known), None);
    assert_eq!(known_verb_len("/", known), None);
    assert_eq!(known_verb_len("", known), None);
}

/// Runs merge chars of one look and keep every char.
#[test]
fn runs_merge_chars_of_one_look() {
    let looks = looked("ab @c d", None);
    assert_eq!(
        runs(&looks),
        vec![(0..3, Look::Plain), (3..5, Look::Path), (5..7, Look::Plain)]
    );
    assert!(runs(&[]).is_empty());
}
