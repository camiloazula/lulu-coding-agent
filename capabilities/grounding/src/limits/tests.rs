//! How a text is cut to a cap: a character across the cut stays whole.

use super::*;

/// The byte lengths `cut` leaves of `a`s, a character and `b`s, for a two-,
/// a three- and a four-byte character, with `from` to `to` `a`s before it
/// (`Side::Front`) or `b`s after it (`Side::Back`) and eight of the other:
/// somewhere in the range the character goes across the cut, and somewhere
/// it ends at it.
fn kept(cut: impl Fn(&str) -> String, side: Side, from: usize, to: usize) -> String {
    ["é", "€", "😀"]
        .iter()
        .map(|character| {
            let lengths: Vec<String> = (from..=to)
                .map(|count| {
                    let (before, after) = match side {
                        Side::Front => (count, 8),
                        Side::Back => (8, count),
                    };
                    let text = format!("{}{character}{}", "a".repeat(before), "b".repeat(after));
                    cut(&text).len().to_string()
                })
                .collect();
            format!("{character} {}", lengths.join(" "))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Which run of letters [`kept`] lengthens.
#[derive(Clone, Copy)]
enum Side {
    Front,
    Back,
}

#[test]
fn a_truncated_text_is_cut_before_a_character_across_the_cut() {
    assert_eq!(
        kept(|text| truncate(text, 6), Side::Front, 2, 6),
        "é 9 9 9 8 9, € 9 9 7 8 9, 😀 9 6 7 8 9"
    );
}

#[test]
fn a_shown_name_starts_after_a_character_across_the_cut() {
    assert_eq!(
        kept(shown_name, Side::Back, 33, 38),
        "é 40 40 40 39 40 40, € 40 40 38 39 40 40, 😀 40 37 38 39 40 40"
    );
}
