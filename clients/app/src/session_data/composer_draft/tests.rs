//! What the composer holds: images and pastes behind chips, removing them, carrying them.

use super::*;

/// A file the loader takes for a PNG: the real signature, then filler.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n-test-filler";

fn long(lines: usize) -> String {
    "line\n".repeat(lines)
}

#[test]
fn an_attached_image_has_a_chip_and_reaches_the_model_as_an_image_part() {
    let mut held = ComposerHeld::default();
    let chip = held.attach_image("shot.png", PNG.to_vec()).unwrap();
    assert_eq!(chip, "[Image #1]");
    let sent = held.submit(&format!("what is this {chip}?")).unwrap();
    assert_eq!(sent.images.len(), 1);
    assert!(matches!(
        &sent.images[0],
        Part::Image { media_type, .. } if media_type == "image/png"
    ));
    assert_eq!(
        sent.text, "what is this [Image #1]?",
        "the chip stays in the words"
    );
    assert!(
        held.images_in("[Image #1]").is_empty(),
        "a send uses them up"
    );
}

#[test]
fn an_image_whose_chip_was_edited_out_is_not_sent() {
    let mut held = ComposerHeld::default();
    let chip = held.attach_image("a.png", PNG.to_vec()).unwrap();
    assert_eq!(held.images_in(&format!("x {chip}")).len(), 1);
    let sent = held.submit("no chip here").unwrap();
    assert!(sent.images.is_empty());
}

#[test]
fn chip_numbers_are_shared_by_images_and_pastes_and_never_repeat() {
    let mut held = ComposerHeld::default();
    assert_eq!(
        held.hold_paste(&long(5)).unwrap(),
        "[Pasted text #1 · 5 lines]"
    );
    assert_eq!(
        held.attach_image("a.png", PNG.to_vec()).unwrap(),
        "[Image #2]"
    );
    assert_eq!(
        held.hold_paste(&long(9)).unwrap(),
        "[Pasted text #3 · 9 lines]"
    );
}

#[test]
fn a_short_paste_goes_in_as_it_is() {
    let mut held = ComposerHeld::default();
    assert_eq!(held.hold_paste("one line"), None);
    assert_eq!(held.hold_paste(&long(3)), None);
    assert!(held.hold_paste(&"x".repeat(801)).is_some());
}

#[test]
fn a_long_paste_is_swapped_for_its_text_when_sent_and_kept_in_the_words() {
    let mut held = ComposerHeld::default();
    let body = long(5);
    let chip = held.hold_paste(&body).unwrap();
    let sent = held.submit(&format!("why does {chip} fail")).unwrap();
    assert_eq!(sent.text, format!("why does {body} fail"));
    assert_eq!(sent.shown, format!("why does {chip} fail"));
    // The chip recalled from history still names its text.
    let again = held.older().unwrap();
    assert_eq!(again, sent.shown);
    let resent = held.submit(&again).unwrap();
    assert_eq!(resent.text, sent.text);
}

#[test]
fn the_paste_cards_say_the_size_and_the_first_line() {
    let mut held = ComposerHeld::default();
    let chip = held
        .hold_paste(&format!("fn main() {{\n{}", long(40)))
        .unwrap();
    let cards = held.pastes_in(&format!("a {chip} b {chip}"));
    assert_eq!(cards.len(), 1, "one paste, one card");
    assert_eq!(cards[0].size, "41 lines");
    assert_eq!(cards[0].first_line, "fn main() {");
    assert!(held
        .pastes_in("an edited [Pasted text #1 · 9 lines]")
        .is_empty());
}

#[test]
fn removing_a_chip_touches_only_its_place_and_one_blank() {
    let mut held = ComposerHeld::default();
    let chip = held.attach_image("a.png", PNG.to_vec()).unwrap();
    // Indented code elsewhere in the message keeps every blank.
    let text = format!("fn f() {{\n    let x  = 1;\n}}\nsee {chip} now");
    let without = held.remove_chip(&text, &chip);
    assert_eq!(without, "fn f() {\n    let x  = 1;\n}\nsee now");
    assert_eq!(held.remove_chip(&format!("only {chip}"), &chip), "only");
    assert_eq!(held.remove_chip(&format!("{chip} first"), &chip), "first");
    assert_eq!(
        held.remove_chip("no chip here", "[Image #9]"),
        "no chip here"
    );
}

#[test]
fn a_queued_messages_images_can_be_put_back_under_their_chips() {
    let mut held = ComposerHeld::default();
    let chip = held.attach_image("a.png", PNG.to_vec()).unwrap();
    let sent = held.submit(&format!("look {chip}")).unwrap();
    assert_eq!(sent.attached.len(), 1);
    assert!(held.images_in(&sent.shown).is_empty());
    held.restore(sent.attached.clone());
    held.restore(sent.attached);
    assert_eq!(held.images_in(&sent.shown).len(), 1, "once, not twice");
    assert_eq!(held.submit(&sent.shown).unwrap().images.len(), 1);
}

#[test]
fn what_the_chips_stand_for_can_be_carried_to_another_composer() {
    let mut left = ComposerHeld::default();
    let image = left.attach_image("a.png", PNG.to_vec()).unwrap();
    let body = long(5);
    let paste = left.hold_paste(&body).unwrap();
    // An image whose chip was edited out of the text stays behind.
    left.attach_image("b.png", PNG.to_vec()).unwrap();
    let text = format!("look {image} and {paste}");
    let carried = left.carried(&text);

    // The other composer already holds a paste of its own: the numbers
    // it gives out next start above the carried ones.
    let mut right = ComposerHeld::default();
    right.restore_carried(carried);
    assert!(right.holds(Chip::Image(1), &image), "the image is held");
    assert!(right.holds(Chip::Paste(2), &paste), "so is the paste");
    assert_eq!(right.images_in(&text).len(), 1);
    assert_eq!(right.pastes_in(&text).len(), 1);
    assert!(
        right.images_in("[Image #3]").is_empty(),
        "only what the text names is carried"
    );
    assert_eq!(right.expand(&text), format!("look {image} and {body}"));
    assert!(
        right.looks(&text).contains(&Look::ImageChip),
        "the chips are coloured"
    );
    assert_eq!(
        right.attach_image("c.png", PNG.to_vec()).unwrap(),
        "[Image #3]",
        "a new chip does not repeat a carried one"
    );
    let sent = right.submit(&text).unwrap();
    assert_eq!(sent.images.len(), 1, "the image reaches the model");
    assert_eq!(sent.text, format!("look {image} and {body}"));
}

#[test]
fn removing_a_chip_removes_its_attachment_and_its_words() {
    let mut held = ComposerHeld::default();
    let chip = held.attach_image("a.png", PNG.to_vec()).unwrap();
    let text = held.remove_chip(&format!("see {chip} now"), &chip);
    assert_eq!(text, "see now");
    assert!(held.images_in(&format!("x {chip}")).is_empty());
}

#[test]
fn only_a_held_chip_is_coloured() {
    let mut held = ComposerHeld::default();
    let chip = held.attach_image("a.png", PNG.to_vec()).unwrap();
    let text = format!("{chip} [Image #9]");
    let looks = held.looks(&text);
    assert!(looks[..chip.chars().count()]
        .iter()
        .all(|look| *look == Look::ImageChip));
    assert!(looks[chip.chars().count() + 1..]
        .iter()
        .all(|look| *look == Look::Plain));
}

#[test]
fn history_walks_back_and_forth_and_ends_on_an_empty_composer() {
    let mut held = ComposerHeld::default();
    assert_eq!(held.older(), None, "nothing sent yet");
    assert_eq!(held.newer(), None, "not browsing");
    held.submit("first").unwrap();
    held.submit("second").unwrap();
    assert_eq!(held.older().as_deref(), Some("second"));
    assert!(held.browsing());
    assert_eq!(held.older().as_deref(), Some("first"));
    assert_eq!(held.older().as_deref(), Some("first"), "the oldest stays");
    assert_eq!(held.newer().as_deref(), Some("second"));
    assert_eq!(held.newer().as_deref(), Some(""), "past the newest, empty");
    assert!(!held.browsing());
}

#[test]
fn a_message_sent_twice_in_a_row_is_kept_once() {
    let mut held = ComposerHeld::default();
    held.submit("first").unwrap();
    held.submit("again").unwrap();
    held.submit("again").unwrap();
    assert_eq!(held.older().as_deref(), Some("again"));
    assert_eq!(
        held.older().as_deref(),
        Some("first"),
        "the second `↑` goes to the message before the repeat"
    );
}

#[test]
fn keep_sent_records_once() {
    let mut held = ComposerHeld::default();
    let typed = held.submit("typed").unwrap();
    held.submit("after").unwrap();
    held.keep_sent(&typed);
    assert_eq!(held.older().as_deref(), Some("after"), "kept already");
    assert_eq!(held.older().as_deref(), Some("typed"));
    held.stop_browsing();
    held.keep_sent(&Submission {
        shown: "prompt".to_string(),
        text: "prompt".to_string(),
        images: Vec::new(),
        attached: Vec::new(),
    });
    assert_eq!(held.older().as_deref(), Some("prompt"), "never submitted");
    assert_eq!(held.older().as_deref(), Some("after"));
}

#[test]
fn the_history_keeps_the_last_2000() {
    let mut held = ComposerHeld::default();
    for sent in 0..2_001 {
        held.submit(&format!("message {sent}")).unwrap();
    }
    let mut oldest = None;
    while let Some(text) = held.older() {
        if oldest.as_ref() == Some(&text) {
            break;
        }
        oldest = Some(text);
    }
    assert_eq!(
        oldest.as_deref(),
        Some("message 1"),
        "the very first message is dropped"
    );
}

#[test]
fn history_brings_the_images_back_under_their_chips() {
    let mut held = ComposerHeld::default();
    let chip = held.attach_image("a.png", PNG.to_vec()).unwrap();
    let sent = held.submit(&format!("look {chip}")).unwrap();
    assert!(held.images_in(&sent.shown).is_empty());
    let recalled = held.older().unwrap();
    assert_eq!(held.images_in(&recalled).len(), 1);
    let again = held.submit(&recalled).unwrap();
    assert_eq!(again.images.len(), 1);
}

/// Images are found by the entry's exact text, as in the TUI: a chip
/// typed by hand into a later send brings back the images an earlier
/// send with the same words had.
#[test]
fn an_entry_brings_back_the_images_sent_under_its_exact_text() {
    let mut held = ComposerHeld::default();
    let chip = held.attach_image("a.png", PNG.to_vec()).unwrap();
    let first = held.submit(&format!("look {chip}")).unwrap();
    held.submit("between").unwrap();
    let typed = held.submit(&first.shown).unwrap();
    assert!(typed.images.is_empty(), "nothing was held to send");
    let recalled = held.older().unwrap();
    assert_eq!(recalled, first.shown);
    assert_eq!(held.images_in(&recalled).len(), 1);
}

#[test]
fn nothing_blank_is_sent() {
    let mut held = ComposerHeld::default();
    assert!(held.submit("  \n ").is_none());
}

#[test]
fn a_known_command_is_the_verb_and_a_path_is_not() {
    assert_eq!(known_verb_len("/model gpt"), Some(6));
    assert_eq!(known_verb_len("/permissions"), Some(12), "an alias counts");
    assert_eq!(known_verb_len("/Users/me/shot.png"), None);
    assert_eq!(known_verb_len("/nope"), None);
}

#[test]
fn something_that_is_not_an_image_is_refused_in_words() {
    let mut held = ComposerHeld::default();
    let error = held
        .attach_image("x.png", b"plain text".to_vec())
        .unwrap_err();
    assert_eq!(
        refusal(&error),
        "Could not attach it: the data is not a png, jpeg, gif, or webp image."
    );
    let big = ImageLoadError::TooLarge {
        bytes: 7 * 1024 * 1024,
    };
    assert_eq!(refusal(&big), "That image is 7 MB; the limit is 5 MB.");
}

#[test]
fn a_file_is_read_when_its_name_and_size_say_image() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("shot.png");
    std::fs::write(&png, PNG).unwrap();
    let mut held = ComposerHeld::default();
    assert_eq!(held.attach_image_file(&png).unwrap(), "[Image #1]");
    assert_eq!(held.images_in("[Image #1]")[0].name, "shot.png");
    let text = dir.path().join("notes.txt");
    std::fs::write(&text, "hi").unwrap();
    assert!(matches!(
        held.attach_image_file(&text),
        Err(ImageLoadError::UnsupportedType { .. })
    ));
}

#[test]
fn sizes_read_in_kb_and_mb() {
    assert_eq!(size_words(412 * 1024), "412 KB");
    assert_eq!(size_words(1), "1 KB");
    assert_eq!(size_words(3 * 1024 * 1024 / 2), "1.5 MB");
}
