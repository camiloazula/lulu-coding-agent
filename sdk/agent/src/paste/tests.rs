//! Long pastes: when a paste is long, its chip, finding chips, and holding their text.

use super::*;

fn chars(text: &str) -> Vec<char> {
    text.chars().collect()
}

fn lines(n: usize) -> String {
    (1..=n)
        .map(|i| format!("line {i}\n"))
        .collect::<Vec<_>>()
        .concat()
}

#[test]
fn four_lines_or_801_chars_are_long_and_less_is_not() {
    assert!(!is_long(&lines(3)));
    assert!(is_long(&lines(4)));
    assert!(!is_long(&"x".repeat(800)));
    assert!(is_long(&"x".repeat(801)));
    assert!(!is_long(""));
}

#[test]
fn a_trailing_newline_is_not_a_line() {
    assert!(!is_long("a\nb\nc\n"));
    assert!(!is_long("a\nb\nc"));
}

#[test]
fn the_chip_says_lines_or_chars_for_one_long_line() {
    assert_eq!(chip_label(3, &lines(212)), "[Pasted text #3 · 212 lines]");
    assert_eq!(
        chip_label(1, &"x".repeat(4_100)),
        "[Pasted text #1 · 4,100 chars]"
    );
    assert_eq!(
        chip_label(2, &format!("{}\n", "x".repeat(900))),
        "[Pasted text #2 · 901 chars]",
        "one line is counted in chars, its newline among them"
    );
}

#[test]
fn newlines_are_normalised() {
    assert_eq!(normalise_newlines("a\r\nb\rc\n"), "a\nb\nc\n");
}

#[test]
fn a_chip_is_found_where_it_sits() {
    let text = chars("why [Pasted text #12 · 40 lines] and [Pasted text #3 · 5,000 chars]!");
    let found = chip_ranges(&text);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].1, 12);
    assert_eq!(
        text[found[0].0.clone()].iter().collect::<String>(),
        "[Pasted text #12 · 40 lines]"
    );
    assert_eq!(found[1].1, 3);
    assert_eq!(
        text[found[1].0.clone()].iter().collect::<String>(),
        "[Pasted text #3 · 5,000 chars]"
    );
}

#[test]
fn two_chips_in_a_row_are_two() {
    let text = chars("[Pasted text #1 · 9 lines][Pasted text #2 · 9 lines]");
    assert_eq!(chip_ranges(&text).len(), 2);
}

#[test]
fn text_that_only_looks_like_a_chip_is_not_one() {
    for not_a_chip in [
        "[Pasted text #]",
        "[Pasted text # · 9 lines]",
        "[Pasted text #1]",
        "[Pasted text #1 - 9 lines]",
        "[Pasted text #1 · 9 lines",
        "[Pasted text #1 · 9\nlines]",
        "[Pasted text #99999999999999999999999999 · 9 lines]",
        "[Image #1]",
        "Pasted text #1 · 9 lines",
    ] {
        let found = chip_ranges(&chars(not_a_chip));
        assert!(found.is_empty(), "{not_a_chip:?} -> {found:?}");
    }
}

#[test]
fn a_chip_inside_a_broken_one_is_still_found() {
    let text = chars("[Pasted text #1 · [Pasted text #2 · 9 lines]");
    let found = chip_ranges(&text);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].1, 2);
}

fn held(id: usize, text: &str) -> HashMap<usize, PastedText> {
    let chip = chip_label(id, text);
    HashMap::from([(
        id,
        PastedText {
            chip,
            text: text.to_string(),
        },
    )])
}

#[test]
fn a_held_chip_is_swapped_for_its_text_and_an_edited_one_stays() {
    let body = lines(5);
    let pastes = held(1, &body);
    let chip = chip_label(1, &body);
    assert_eq!(
        expand(&format!("see {chip} now"), &pastes),
        format!("see {body} now")
    );
    let edited = chip.replace("5 lines", "6 lines");
    assert_eq!(expand(&edited, &pastes), edited, "an edited chip is text");
    let other = chip_label(2, &body);
    assert_eq!(expand(&other, &pastes), other, "no paste #2 is held");
    assert_eq!(expand("plain", &HashMap::new()), "plain");
}

#[test]
fn a_chip_inside_a_pasted_text_is_that_text_not_another_paste() {
    let inner = chip_label(2, &lines(9));
    let body = format!("{inner}\n{}", lines(4));
    let mut pastes = held(1, &body);
    pastes.extend(held(2, &lines(9)));
    let outer = chip_label(1, &body);
    assert_eq!(expand(&outer, &pastes), body);
}

#[test]
fn holding_reads_the_chip_exactly() {
    let body = lines(5);
    let pastes = held(3, &body);
    let chip = chip_label(3, &body);
    assert!(holds(3, &chip, &pastes));
    assert!(!holds(3, "[Pasted text #3 · 6 lines]", &pastes));
    assert!(!holds(4, &chip, &pastes));
    let chars = chars(&format!("a {chip} b"));
    assert_eq!(
        held_ranges(&chars, &pastes),
        vec![2..2 + chip.chars().count()]
    );
}
