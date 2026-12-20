//! What the thought watch does not cut, and what it cuts that is not a loop:
//! the limits `docs/design/engines.md` states, each held at its edge, with
//! the text of the corpus (`run/tests/thoughts/`) as the source of the words.

use std::fmt::Write as _;

use super::shapes::{plugin_names, Jitter, LEAD_CONFIG, LEAD_GROUNDING, LEAD_WATCH};
use super::*;

/// The rule that cuts `text`, and none when it is never cut, in every size
/// of piece.
fn rule_of(text: &str) -> Option<RepeatRule> {
    cut_of(text).map(|(cut, _)| cut.rule)
}

/// The first `count` words of the two leads of the corpus: a passage of up
/// to 436 words that says nothing twice.
fn passage(count: usize) -> String {
    LEAD_WATCH
        .split_whitespace()
        .chain(LEAD_GROUNDING.split_whitespace())
        .take(count)
        .collect::<Vec<&str>>()
        .join(" ")
}

/// A thought that says `passage` `times` times, a remark that is new each
/// time between the sayings.
fn said(passage: &str, times: usize) -> String {
    let mut text = LEAD_CONFIG.to_string();
    for time in 1..=times {
        let _ = write!(
            text,
            "Reading number {time}, for the names and the numbers.\n{passage}\n"
        );
    }
    text
}

/// A walk: each row names a new file and says the same `remark` of `words`
/// words.
fn walk(words: usize, rows: usize) -> String {
    let remark = LEAD_CONFIG
        .split_whitespace()
        .take(words)
        .collect::<Vec<&str>>()
        .join(" ");
    let mut text = LEAD_GROUNDING.to_string();
    for name in plugin_names().into_iter().take(rows) {
        let _ = writeln!(text, "sdk/agent/src/run/{name}.rs: {remark}");
    }
    text
}

/// Up to three sayings of a passage are never cut, however long it is; the
/// same 300 words or more said a fourth time, or 100 words or more a fifth
/// time, with a remark between, are.
#[test]
fn a_passage_said_a_fourth_time_if_long_or_a_fifth_if_short_is_cut() {
    for words in [50, 100, 200, 300, 436] {
        assert_eq!(
            rule_of(&said(&passage(words), 3)),
            None,
            "{words} words, 3 times"
        );
    }
    assert_eq!(
        rule_of(&said(&passage(436), 4)),
        Some(RepeatRule::StaleTally)
    );
    assert_eq!(
        rule_of(&said(&passage(300), 4)),
        Some(RepeatRule::StaleTally)
    );
    assert_eq!(rule_of(&said(&passage(200), 4)), None);
    assert_eq!(
        rule_of(&said(&passage(200), 5)),
        Some(RepeatRule::StaleTally)
    );
    assert_eq!(rule_of(&said(&passage(100), 4)), None);
    assert_eq!(
        rule_of(&said(&passage(100), 5)),
        Some(RepeatRule::StaleStreak)
    );
    assert_eq!(rule_of(&said(&passage(50), 5)), None);
}

/// A walk that says the same remark about every file is cut once the remark
/// is long and the rows many: 22 words in a row for 30 rows, 30 words for 20;
/// a remark of 10 words or fewer is never cut, up to 100 rows.
#[test]
fn a_walk_is_cut_by_a_long_remark_and_many_rows_and_never_by_a_short_one() {
    for words in [6, 10] {
        assert_eq!(rule_of(&walk(words, 100)), None, "{words} words, 100 rows");
    }
    assert_eq!(rule_of(&walk(14, 60)), None);
    assert_eq!(rule_of(&walk(22, 20)), None);
    assert_eq!(rule_of(&walk(22, 30)), Some(RepeatRule::StaleTally));
    assert_eq!(rule_of(&walk(30, 10)), None);
    assert_eq!(rule_of(&walk(30, 20)), Some(RepeatRule::StaleTally));
}

/// Rows that differ only by a counter or a clock are the same words, and are
/// cut about a hundred words after the fourth row; pure counting is cut past
/// a hundred numbers.
#[test]
fn rows_of_a_counter_or_a_clock_and_pure_counting_are_cut_past_a_hundred_words() {
    let log = |rows: usize| {
        let mut text = format!("{LEAD_GROUNDING}The log shows:\n");
        for row in 0..rows {
            let _ = writeln!(
                text,
                "09:53:{:02} WARN retrying the request after a 429 (attempt 3 of 5)",
                17 + row
            );
        }
        text
    };
    assert_eq!(rule_of(&log(10)), None);
    assert_eq!(rule_of(&log(20)), Some(RepeatRule::StaleStreak));
    let counting = |last: usize| {
        let numbers: Vec<String> = (1..=last).map(|number| number.to_string()).collect();
        format!(
            "{LEAD_GROUNDING}The lines are numbered {}.\n",
            numbers.join(", ")
        )
    };
    assert_eq!(rule_of(&counting(100)), None);
    assert_eq!(rule_of(&counting(120)), Some(RepeatRule::StaleStreak));
}

/// A licence text said under each crate that carries it is a passage said
/// again: three crates are not cut, five are.
#[test]
fn a_licence_text_under_five_crates_is_the_fifth_saying() {
    const LICENCE: &str =
        "Permission is hereby granted, free of charge, to any person obtaining a \
        copy of this software and associated documentation files (the \"Software\"), to deal in \
        the Software without restriction, including without limitation the rights to use, copy, \
        modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and \
        to permit persons to whom the Software is furnished to do so, subject to the following \
        conditions: The above copyright notice and this permission notice shall be included in \
        all copies or substantial portions of the Software. THE SOFTWARE IS PROVIDED \"AS IS\", \
        WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE \
        WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.";
    let notices = |crates: usize| {
        let mut text = LEAD_CONFIG.to_string();
        for name in plugin_names().into_iter().take(crates) {
            let _ = write!(text, "### {name} 1.0.0\n\n{LICENCE}\n\n");
        }
        text
    };
    assert_eq!(rule_of(&notices(3)), None);
    assert_eq!(rule_of(&notices(5)), Some(RepeatRule::StaleStreak));
}

/// What says something new at every word is not read: random digits, in
/// words of 16 or in groups, never are; one at a time, with a space between,
/// they are four-word grams of ten symbols and come round, and the tally
/// reaches its bar only past 60 KB of them.
#[test]
fn random_digits_are_read_only_one_at_a_time_and_late() {
    let mut jitter = Jitter::new();
    let digits: String = (0..30_000)
        .map(|_| char::from(b'0' + u8::try_from(jitter.below(10)).expect("a digit")))
        .collect();
    let apart = |count: usize, size: usize| {
        let groups: Vec<&str> = digits.as_bytes()[..count]
            .chunks(size)
            .map(|group| std::str::from_utf8(group).expect("digits"))
            .collect();
        format!("{LEAD_GROUNDING}{}", groups.join(" "))
    };
    assert_eq!(
        rule_of(&format!("{LEAD_GROUNDING}{digits}")),
        None,
        "joined"
    );
    assert_eq!(rule_of(&apart(30_000, 2)), None, "pairs");
    assert_eq!(rule_of(&apart(30_000, 4)), None, "fours");
    assert_eq!(rule_of(&apart(20_000, 1)), None, "one at a time, 40 KB");
    let (cut, fed) = cut_of(&apart(30_000, 1)).expect("one at a time, 60 KB");
    assert_eq!(cut.rule, RepeatRule::StaleTally);
    assert!(fed > 50_000, "cut after {fed}");
}

/// A word for `number`, in letters, no two alike.
fn spelled(mut number: usize) -> String {
    let mut word = String::from("lulu");
    loop {
        word.push(char::from(
            b'a' + u8::try_from(number % 26).expect("a letter"),
        ));
        number /= 26;
        if number == 0 {
            return word;
        }
    }
}

/// A block of fixed lines with one line that is new in every copy is cut by
/// the chorus when the fixed lines outnumber the new ones: three fixed lines
/// and one new, or two and one. One fixed line and one new take each other
/// off, and a name that never comes round keeps the loop from being read.
#[test]
fn a_block_is_read_by_the_chorus_only_where_its_fixed_lines_outnumber_the_new_ones() {
    let loop_of = |fixed: &[&str], new: &str| {
        let mut text = LEAD_GROUNDING.to_string();
        for number in 0..400 {
            for line in fixed {
                let _ = writeln!(text, "{line}");
            }
            let _ = writeln!(text, "{}", new.replace("{}", &spelled(number)));
        }
        text
    };
    let fixed = [
        "Wait, the check says 11.",
        "But I counted 5 plugins.",
        "Let me look again.",
    ];
    let new = "Maybe {} is the sixth one.";
    for lines in [3, 2] {
        let (cut, fed) = cut_of(&loop_of(&fixed[..lines], new)).expect("a cut");
        assert_eq!(cut.rule, RepeatRule::StaleChorus, "{lines} fixed lines");
        assert!(fed < 8_000, "{lines} fixed lines: cut after {fed}");
    }
    let text = loop_of(&fixed[..1], new);
    assert!(text.len() > 16_000);
    assert_eq!(rule_of(&text), None, "one fixed line and one new");
    assert_eq!(peak_of(&text).chorus, 1);
    // Two new lines in a copy outweigh two fixed ones.
    let mut text = LEAD_GROUNDING.to_string();
    for number in 0..400 {
        let _ = write!(
            text,
            "{}\n{}\nMaybe {} is it.\nOr maybe {}b is.\n",
            fixed[0],
            fixed[1],
            spelled(number),
            spelled(number)
        );
    }
    assert_eq!(rule_of(&text), None, "two fixed lines and two new");
}

/// A walk with a fixed line or two under each heading is a block coming
/// round with a new line in each copy, and is cut once its rows are many: a
/// fixed line under each heading never; two, after about 40 rows; three,
/// after about 20 (`checklist_walk_*` of the corpus).
#[test]
fn a_checklist_walk_with_two_fixed_lines_is_cut_after_about_forty_rows() {
    let walk = |fixed: usize, rows: usize| {
        let lines = [
            "- Reads the retry budget: no",
            "- Needs a change for the new key: no",
            "- Has tests that pin the default: no",
        ];
        let mut text = LEAD_CONFIG.to_string();
        for name in plugin_names().into_iter().cycle().take(rows).enumerate() {
            let _ = writeln!(
                text,
                "### sdk/agent/src/run/{}{}.rs",
                name.1,
                spelled(name.0)
            );
            for line in &lines[..fixed] {
                let _ = writeln!(text, "{line}");
            }
        }
        text
    };
    assert_eq!(rule_of(&walk(1, 150)), None);
    assert_eq!(rule_of(&walk(2, 30)), None);
    assert_eq!(rule_of(&walk(2, 50)), Some(RepeatRule::StaleChorus));
    assert_eq!(rule_of(&walk(3, 15)), None);
    assert_eq!(rule_of(&walk(3, 30)), Some(RepeatRule::StaleChorus));
}

/// A list of tags that count up (`v1.N.0`) is a count with the same words
/// around it in every line: thirty are inside the line (98 words of the
/// streak's 100; the corpus holds them) and forty are cut.
#[test]
fn a_list_of_tags_that_count_up_is_cut_past_about_thirty() {
    let tags = |count: usize| {
        let mut text = format!("{LEAD_CONFIG}The tags of the repository:\n");
        for minor in 0..count {
            let _ = writeln!(text, "v1.{minor}.0");
        }
        text
    };
    assert_eq!(rule_of(&tags(30)), None);
    assert_eq!(rule_of(&tags(40)), Some(RepeatRule::StaleStreak));
}
