//! The palette's match: a word's start, the order of matches, an empty query, characters.

#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;

#[test]
fn word_start_wants_the_query_at_a_words_start() {
    let text = "Open the last step in full: output, diff, reasoning";
    assert_eq!(word_start(text, "open").map(|m| m.rank), Some(START));
    assert_eq!(
        word_start(text, "Diff"),
        Some(Match {
            rank: INSIDE,
            hits: (36..40).collect()
        })
    );
    assert!(word_start(text, "reason").is_some());
    assert!(word_start(text, "last step").is_some());
    assert_eq!(word_start(text, "if"), None, "inside a word");
    assert_eq!(word_start(text, "otpt"), None, "never letters apart");
    assert_eq!(word_start(text, " "), None);
    assert_eq!(word_start("ab", "abc"), None);
}

#[test]
fn a_match_at_the_start_beats_one_inside_which_beats_letters_apart() {
    assert_eq!(
        fuzzy("model", "mo"),
        Some(Match {
            rank: START,
            hits: vec![0, 1]
        })
    );
    assert_eq!(
        fuzzy("/model", "OD"),
        Some(Match {
            rank: INSIDE,
            hits: vec![2, 3]
        })
    );
    assert_eq!(
        fuzzy("model", "mdl"),
        Some(Match {
            rank: SPREAD,
            hits: vec![0, 2, 4]
        })
    );
    assert_eq!(fuzzy("model", "ml0"), None);
    assert_eq!(fuzzy("model", "lm"), None, "the letters keep their order");
}

#[test]
fn an_empty_query_matches_everything_and_bolds_nothing() {
    assert_eq!(
        fuzzy("anything", "  "),
        Some(Match {
            rank: START,
            hits: Vec::new()
        })
    );
    assert_eq!(within("anything", ""), None);
}

#[test]
fn within_wants_the_query_whole() {
    assert_eq!(
        within("http://localhost:8000/v1", "LOCALHOST"),
        Some(Match {
            rank: INSIDE,
            hits: (7..16).collect()
        })
    );
    assert_eq!(within("localhost", "lclhst"), None);
}

#[test]
fn hits_count_characters_not_bytes() {
    assert_eq!(
        fuzzy("café au lait", "au").map(|m| m.hits),
        Some(vec![5, 6])
    );
}
