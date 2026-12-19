//! The words of a count claim: what a number counts, and what speaks of a search.

use super::*;

#[test]
fn claimed_counts_reads_counts_not_positions() {
    assert_eq!(
        claimed_counts("found 12 matches of needle", "needle", false),
        [12]
    );
    assert_eq!(
        claimed_counts("needle appears 4 times", "needle", false),
        [4]
    );
    assert_eq!(
        claimed_counts("there are 5 `unwrap(` calls", "unwrap(", false),
        [5]
    );
    assert!(claimed_counts("line 12 matches needle", "needle", false).is_empty());
    assert!(claimed_counts("the first 3 hits for needle", "needle", false).is_empty());
    assert!(claimed_counts("needle is in 2 files", "needle", false).is_empty());
    assert!(claimed_counts("needle2 matches", "needle", false).is_empty());
    assert!(claimed_counts("v1.5 matches needle", "needle", false).is_empty());
}

/// A number is a count of matches when a count noun follows it, or the
/// pattern as code, or the pattern and a noun of matches; the pattern as a
/// plain word of prose is a count of things.
#[test]
fn claimed_counts_reads_a_count_of_things_as_no_claim() {
    for sentence in [
        "5 plugins installed",
        "there are 5 plugins",
        "5 unwraps in total",
    ] {
        let pattern = if sentence.contains("unwrap") {
            "unwrap"
        } else {
            "plugins"
        };
        assert!(
            claimed_counts(sentence, pattern, false).is_empty(),
            "{sentence}"
        );
    }
    assert_eq!(
        claimed_counts("5 `plugins` in the file", "plugins", false),
        [5]
    );
    assert_eq!(claimed_counts("7 todo comments", "todo", false), [7]);
    assert_eq!(claimed_counts("5 unwrap matches", "unwrap", false), [5]);
    assert_eq!(
        claimed_counts("344 unwrap( in all", "unwrap(", false),
        [344]
    );
}

/// A sentence speaks of a search when it quotes the pattern as code, the
/// pattern is no plain words, a word of search is in it, or a noun of code
/// follows the pattern.
#[test]
fn a_sentence_speaks_of_a_search_only_in_its_words() {
    for (sentence, pattern) in [
        ("the `plugins` are listed", "plugins"),
        ("it printed \"plugins\" once", "plugins"),
        ("there are 5 unwrap( in all", "unwrap("),
        ("foo_bar is gone", "foo_bar"),
        ("the grep printed 5 matches for plugins", "plugins"),
        ("plugins appears twice", "plugins"),
        ("11 hits", "plugins"),
        ("the search returned 12 results for needle", "needle"),
        ("there are 12 instances of needle", "needle"),
        ("needle is used 12 times", "needle"),
        ("7 todo comments", "todo"),
        ("no todo markers (3 macros)", "todo"),
        ("the todo ) calls", "todo"),
    ] {
        assert!(speaks_of_search(sentence, pattern, false), "{sentence}");
    }
    for (sentence, pattern) in [
        ("this machine has 5 plugins installed", "plugins"),
        ("there are zero plugins enabled", "plugins"),
        ("the plugins folder does not exist", "plugins"),
        ("5 unwraps in total", "unwrap"),
        ("the todo list is empty", "todo"),
    ] {
        assert!(!speaks_of_search(sentence, pattern, false), "{sentence}");
    }
}

/// A pattern written in capitals (`TODO`) is a marker searched for, so what a
/// sentence counts of it is a count of its matches, plural or not; written in
/// lowercase it is a word of prose.
#[test]
fn a_pattern_written_in_capitals_is_code() {
    assert!(is_in_capitals("TODO"));
    assert!(is_in_capitals("FIXME:"));
    assert!(is_in_capitals("XXX"));
    assert!(!is_in_capitals("todo"));
    assert!(!is_in_capitals("Todo"));
    assert!(!is_in_capitals("A"));
    assert!(!is_in_capitals("42"));
    for sentence in [
        "there are zero todos left in the code",
        "the todo list is empty",
    ] {
        assert!(speaks_of_search(sentence, "todo", true), "{sentence}");
        assert!(!speaks_of_search(sentence, "todo", false), "{sentence}");
    }
    assert_eq!(claimed_counts("3 todos", "todo", true), [3]);
    assert_eq!(claimed_counts("12 todo lines", "todo", true), [12]);
    assert_eq!(claimed_counts("3 todo in the code", "todo", true), [3]);
    assert!(claimed_counts("3 todoist tasks", "todo", true).is_empty());
    assert!(claimed_counts("3 todos", "todo", false).is_empty());
    assert_eq!(claimed_counts("12 todo lines", "todo", false), [12]);
}
