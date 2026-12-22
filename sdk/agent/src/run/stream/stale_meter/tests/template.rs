//! Tests of the stale meter's fourth bar, the template bar.

use super::*;
use crate::run::stream::stale_meter::MAX_LINES;

/// A bar of five template lines, the other three bars out of the way.
const SMALL: StalePolicy = StalePolicy {
    template_bar: 5,
    chorus_bar: usize::MAX / 4,
    streak_words: usize::MAX / 4,
    tally_words: usize::MAX / 4,
    ..StalePolicy::THINKING
};

/// The same, with a bar no text here reaches.
const COUNTING: StalePolicy = StalePolicy {
    template_bar: 1000,
    ..SMALL
};

const FIXED: &str = "the check says eleven\n";

/// `count` copies from copy `from` of a fixed line and then `changing`, its
/// `{}` a name that no other copy says.
fn pairs(from: usize, count: usize, changing: &str) -> String {
    (from..from + count).fold(String::new(), |mut text, copy| {
        let name = format!("lulu-{}", spelled(copy));
        let _ = writeln!(text, "{FIXED}{}", changing.replace("{}", &name));
        text
    })
}

/// The template score of `text`, which ends in a line break.
fn score_of(text: &str) -> usize {
    meter_after(COUNTING, text, 1).0.template.score.amount
}

/// A sentence with a new name in each copy is a template line from the
/// seventh copy on: its other words have to be said three times before they
/// are not holes, and then the skeleton itself three times.
#[test]
fn a_sentence_with_a_new_name_is_a_template_line_once_its_skeleton_is_said() {
    let changing = "maybe {} is the sixth one";
    assert_eq!(score_of(&pairs(0, 6, changing)), 0);
    assert_eq!(score_of(&pairs(0, 7, changing)), 1);
    assert_eq!(score_of(&pairs(0, 30, changing)), 24);
    let peak = peak_of(COUNTING, &pairs(0, 30, changing));
    assert_eq!((peak.template, peak.chorus), (24, 1), "{peak:?}");
}

/// A template line adds one only when a fixed line was said since the last
/// template line, so a list of rows with no fixed line among them adds
/// nothing. A fixed line may be short: one word is enough.
#[test]
fn a_template_line_adds_one_only_after_a_fixed_line() {
    let rows = (0..40).fold(String::new(), |mut text, row| {
        let _ = writeln!(text, "maybe lulu-{} is the sixth one", spelled(row));
        text
    });
    assert_eq!(score_of(&rows), 0);
    // One fixed line over two template lines: the second of each pair adds
    // nothing.
    let pair = (0..30).fold(String::new(), |mut text, copy| {
        let _ = writeln!(
            text,
            "{FIXED}maybe lulu-{} is the sixth one\nor maybe lulu-{}b is the one",
            spelled(copy),
            spelled(copy)
        );
        text
    });
    let one_each = score_of(&pair);
    assert!((20..=30).contains(&one_each), "{one_each}");
    let short = pairs(0, 30, "maybe {} is the sixth one").replace(FIXED, "no\n");
    assert_eq!(score_of(&short), 24);
}

/// A line never said that is no template line takes one off, a line said
/// once or twice leaves the score, and it is never under nothing.
#[test]
fn a_wholly_new_line_takes_one_off_the_template_score() {
    let text = pairs(0, 12, "maybe {} is the sixth one");
    assert_eq!(score_of(&text), 6);
    let new = "something else entirely arrives here\n";
    assert_eq!(score_of(&format!("{text}{new}")), 5);
    assert_eq!(score_of(&format!("{text}{new}{new}")), 5);
    assert_eq!(
        score_of(&format!("{text}{new}another thought nobody had\n")),
        4
    );
    assert_eq!(score_of("one new line\nand another\nand a third\n"), 0);
}

/// A line has a skeleton only with three words or more that are not holes,
/// and one or two holes: a number is a hole, holes in a row are one, a path
/// or a hyphenated name is one spaced word, and the marks around a spaced
/// word and its case do not matter.
#[test]
fn a_skeleton_has_three_words_or_more_and_one_or_two_holes() {
    for template in [
        "maybe {} is it",
        "maybe the {} crate is the one",
        "read sdk/agent/{}/src/lib.rs for the answer",
        "**Maybe** the grep, also matched: `{}`.",
        "{} could be it and so could {} too",
        "maybe {} {} {} is the one",
    ] {
        assert!(score_of(&pairs(0, 30, template)) >= 20, "{template}");
    }
    for no_template in [
        "maybe {}",
        "maybe {} too",
        "{}",
        "{} and {} and also {} are it",
    ] {
        assert_eq!(score_of(&pairs(0, 30, no_template)), 0, "{no_template}");
    }
    // A number is a hole however often it was said: here each was said three
    // times before the pairs begin.
    let listed = (0..30).fold(String::new(), |mut text, number| {
        let _ = writeln!(text, "{n} {n} {n}", n = number + 40);
        text
    });
    let numbers = (0..30).fold(listed, |mut text, copy| {
        let _ = writeln!(text, "{FIXED}maybe the count is {}", copy + 40);
        text
    });
    assert!(score_of(&numbers) >= 20);
    // A line with no hole is a line said again, not a template line.
    let same = format!("{FIXED}maybe it is the sixth one\n").repeat(30);
    assert_eq!(score_of(&same), 0);
}

/// Each character of a script written without spaces is a spaced word of its
/// own and half a word of a skeleton.
#[test]
fn a_character_of_a_script_without_spaces_is_half_a_word_of_a_skeleton() {
    let text = pairs(0, 30, "也许 {} 是第六个");
    assert!(score_of(&text) >= 20);
    // Five characters are under three words.
    assert_eq!(score_of(&pairs(0, 30, "也许 {} 是第六")), 0);
}

/// The bar fires at the line break that makes it, from the line at which the
/// score last rose from nothing, in every size of piece; a reply's meter
/// reads it the same, and the peak is forgotten with the others.
#[test]
fn the_template_bar_fires_at_a_line_break_whatever_the_pieces() {
    let text = pairs(0, 20, "maybe {} is the sixth one");
    let whole = meter_after(SMALL, &text, text.len()).1;
    let fire = whole.expect("a fire");
    assert_eq!((fire.bar, fire.words), (StaleBar::Template, 5));
    // Six copies are read before the seventh adds, its changing line.
    let before = pairs(0, 6, "maybe {} is the sixth one").len() + FIXED.len();
    assert_eq!(fire.from, before);
    assert!(text[..fire.detected].ends_with('\n'));
    for step in [1, 3, 7, 64] {
        assert_eq!(meter_after(SMALL, &text, step).1, whole, "pieces of {step}");
    }
    let reply = StalePolicy {
        numbers: Numbers::AsWritten,
        ..SMALL
    };
    let (mut meter, fired) = meter_after(reply, &text, 61);
    assert_eq!(fired, whole);
    assert_eq!(
        StalePolicy::REPLY.template_bar,
        StalePolicy::THINKING.template_bar
    );
    meter.forget_peak();
    assert_eq!(meter.peak().map_or(0, |peak| peak.template), 0);
}

/// Where the text goes on at a later byte, the spaced word and the skeleton
/// of the line begin again.
#[test]
fn skipping_ahead_begins_the_skeleton_again() {
    let mut meter = StaleMeter::new(COUNTING);
    let _ = meter.feed("maybe the count is half");
    meter.skip_to(1000);
    assert_eq!(
        meter.template.skeleton.halves + meter.template.skeleton.holes,
        0
    );
    assert!(!meter.template.spaced_word.begun);
}

/// No more counts of spaced words and of skeletons are kept than the bounds:
/// past them the counts start again.
#[test]
fn the_template_bars_counts_are_bounded() {
    let mut meter = StaleMeter::new(StalePolicy::THINKING);
    for word in 0..MAX_SPACED_WORDS + 500 {
        let _ = meter.feed(&format!("{}\n", spelled(word)));
    }
    assert!(meter.template.said_spaced_words.len() <= MAX_SPACED_WORDS);
    assert!(
        meter.template.said_spaced_words.len() < 1_000,
        "the counts started again"
    );
    // Three words said often around one new number, and then another three:
    // each set of three is a skeleton of its own.
    let mut meter = StaleMeter::new(StalePolicy {
        template_rare: 0,
        ..StalePolicy::THINKING
    });
    for line in 0..MAX_SKELETONS + 500 {
        let name = spelled(line).replace(char::is_whitespace, "");
        let _ = meter.feed(&format!("{name} is here at {line}\n"));
    }
    assert!(meter.template.said_skeletons.len() <= MAX_SKELETONS);
    assert!(
        meter.template.said_skeletons.len() < 1_000,
        "the counts started again"
    );
}

/// A row that holds two or three pairs of a fixed line and a template line
/// adds one, as a row of one pair does: the fixed lines of a row have been
/// said once a row, so only the first pair finds one said more often than at
/// the rise before.
#[test]
fn a_row_of_several_pairs_adds_one() {
    let rows = |pairs: usize| {
        let parts = [
            ("the check says eleven", "maybe {} is the sixth one"),
            ("but five are listed", "or else {} is in the list"),
            ("so count them again", "and then {} has to be read"),
        ];
        (0..30).fold(String::new(), |mut text, row| {
            for (part, (fixed, changing)) in parts.iter().take(pairs).enumerate() {
                let name = format!("lulu-{}", spelled(3 * row + part));
                let _ = writeln!(text, "{fixed}\n{}", changing.replace("{}", &name));
            }
            text
        })
    };
    for pairs in 1..=3 {
        assert_eq!(score_of(&rows(pairs)), 24, "{pairs} pairs a row");
    }
}

/// The high-water mark is of the line counts, and goes with them when they
/// start again: kept, no fixed line could be said more often than it, and a
/// loop that began this late would add nothing.
#[test]
fn line_counts_that_start_again_take_the_high_water_mark_with_them() {
    let mut meter = StaleMeter::new(COUNTING);
    let _ = meter.feed(&pairs(0, 60, "maybe {} is the sixth one"));
    assert_eq!(meter.template.score.amount, 54);
    // New lines past what the line counts hold: each takes one off.
    for line in 0..MAX_LINES {
        let _ = meter.feed(&format!("{}\n", spelled(line + 1_000)));
    }
    assert_eq!(meter.template.score.amount, 0);
    let _ = meter.feed(&pairs(100, 20, "maybe {} is the sixth one"));
    assert!(meter.template.score.amount >= 15, "the bar is read again");
}

/// A line's count stops at 255, where no fixed line can be said more often
/// than at the rise before: each pair still adds one.
#[test]
fn a_fixed_line_said_more_often_than_is_counted_still_adds() {
    assert_eq!(score_of(&pairs(0, 400, "maybe {} is the sixth one")), 394);
}

/// A hole changes the skeleton's hash wherever it stands, at the start of a
/// line too.
#[test]
fn a_hole_at_the_start_of_a_line_changes_its_skeleton() {
    let numbers_only = StalePolicy {
        template_rare: 0,
        ..COUNTING
    };
    let hash = |line: &str| {
        let mut meter = StaleMeter::new(numbers_only);
        let _ = meter.feed(line);
        meter.template.skeleton.hash
    };
    let plain = hash("maybe it is here ");
    assert_ne!(hash("7 maybe it is here "), plain);
    assert_ne!(hash("maybe it is here 7 "), plain);
    assert_ne!(hash("7 maybe it is here 7 "), hash("maybe it is here 7 "));
}
