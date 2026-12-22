//! What the thought watch does not cut, and what it cuts that is not a loop:
//! each limit held at its edge, with the text of the corpus (`run/tests/thoughts/`) as the source of the words.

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
/// and one new, or two and one. Where they do not, one and one or two and
/// two, they take each other off on the chorus, and the new lines, which are
/// template lines, are the template bar's.
#[test]
fn a_block_is_read_by_the_chorus_where_its_fixed_lines_outnumber_the_new_ones() {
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
    let (cut, fed) = cut_of(&text).expect("one fixed line and one new");
    assert_eq!(cut.rule, RepeatRule::StaleTemplate);
    assert!(fed - LEAD_GROUNDING.len() < 2_800, "cut after {fed}");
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
    let (cut, fed) = cut_of(&text).expect("two fixed lines and two new");
    assert_eq!(cut.rule, RepeatRule::StaleTemplate);
    assert!(fed - LEAD_GROUNDING.len() < 4_600, "cut after {fed}");
}

/// The thought that walks `rows` of `headings`, the same remark under each,
/// and the byte at which each row begins.
fn headed(rows: usize, heading: impl Fn(&str) -> String, names: &[String]) -> (String, Vec<usize>) {
    let mut text = LEAD_CONFIG.to_string();
    let mut starts = Vec::new();
    for name in &names[..rows] {
        starts.push(text.len());
        let _ = writeln!(text, "{}\nNo retry budget here.", heading(name));
    }
    (text, starts)
}

/// A walk whose heading is a sentence that names a new thing, with one fixed
/// line under it, is by its words the loop of one fixed line and one template
/// line: the 37 crates are not cut, sixty files are, between the 46th row and
/// the 48th.
#[test]
fn a_walk_with_a_sentence_for_a_heading_and_a_fixed_line_is_cut_past_about_forty_six_rows() {
    let names: Vec<String> = (0..60).map(spelled).collect();
    let sentence = |name: &str| format!("Now let me look at {name}.");
    assert_eq!(rule_of(&headed(37, sentence, &names).0), None);
    let (text, starts) = headed(60, sentence, &names);
    let (cut, fed) = cut_of(&text).expect("sixty rows");
    assert_eq!(cut.rule, RepeatRule::StaleTemplate);
    let row = starts.iter().filter(|start| **start < fed).count();
    assert!((46..=48).contains(&row), "cut in row {row}");
}

/// A heading that is a name or a path, with a word or two around it, has no
/// skeleton: such a walk with one fixed line under each heading is never cut.
#[test]
fn a_walk_with_a_name_for_a_heading_and_a_fixed_line_is_never_cut() {
    let names: Vec<String> = (0..200).map(spelled).collect();
    for (form, heading) in [
        ("### name", "### {}"),
        ("name:", "{}:"),
        ("a path", "### sdk/agent/src/run/{}.rs"),
        ("File: name", "File: {}"),
        ("Checking name now.", "Checking {} now."),
    ] {
        let (text, _) = headed(200, |name| heading.replace("{}", name), &names);
        assert_eq!(rule_of(&text), None, "{form}");
        assert_eq!(peak_of(&text).template, 0, "{form}");
    }
}

/// Each sentence's score is its own, so a walk that went before a loop, of
/// names or of another sentence, does not put the loop's cut off.
#[test]
fn a_loop_after_a_long_walk_with_a_fixed_line_is_cut_as_soon_as_without_one() {
    let names: Vec<String> = (0..200).map(spelled).collect();
    let after = |rows: usize, heading: &str| {
        let (walk, _) = headed(rows, |name| heading.replace("{}", name), &names);
        let mut text = walk.clone();
        for number in 0..400 {
            let name = spelled(number + 1_000);
            let _ = writeln!(
                text,
                "Wait, the check says 11.\nMaybe {name} is the sixth one."
            );
        }
        let (cut, fed) = cut_of(&text).expect("a loop");
        assert_eq!(cut.rule, RepeatRule::StaleTemplate);
        fed - walk.len()
    };
    let none = after(0, "### {}");
    assert!(none < 3_000, "cut after {none}");
    assert_eq!(after(200, "### {}"), none);
    assert_eq!(after(37, "Now let me look at {}."), none);
}

/// The row of `text`, whose rows begin at `starts`, in which it is cut by the
/// template bar.
fn row_cut(text: &str, starts: &[usize]) -> usize {
    let (cut, fed) = cut_of(text).expect("a cut");
    assert_eq!(cut.rule, RepeatRule::StaleTemplate);
    starts.iter().filter(|start| **start < fed).count()
}

/// `rows` rows of the first `count` of five sentences, each naming a new
/// thing and each over the same fixed line, and the byte at which each row
/// begins.
fn sentence_rows(rows: usize, count: usize) -> (String, Vec<usize>) {
    let sentences = [
        "Now let me look at {}.",
        "The main type is {}.",
        "Its tests live beside {} too.",
        "The only caller is {} again.",
        "No one else imports {} here.",
    ];
    let mut text = LEAD_CONFIG.to_string();
    let mut starts = Vec::new();
    for number in 0..rows {
        starts.push(text.len());
        for (part, sentence) in sentences.iter().take(count).enumerate() {
            let name = spelled(count * number + part);
            let _ = writeln!(text, "{}\nChecked.", sentence.replace("{}", &name));
        }
    }
    (text, starts)
}

/// Two, three or four sentences in each row are each counted once a row, the
/// same fixed line under them or not: such a walk is cut where one of a single
/// sentence is, between the 46th row and the 48th. With five the share of all
/// of them gets to the bar first, at about the 38th.
#[test]
fn a_row_of_several_sentences_is_counted_once_for_each() {
    for (count, at) in [(2, 46..=48), (3, 46..=48), (4, 46..=48), (5, 38..=40)] {
        assert_eq!(
            rule_of(&sentence_rows(at.start() - 3, count).0),
            None,
            "{count}"
        );
        let (text, starts) = sentence_rows(60, count);
        let row = row_cut(&text, &starts);
        assert!(at.contains(&row), "{count} sentences: cut in row {row}");
    }
}

/// A template line said once or twice already still adds one, so a function
/// drafted again adds up: the third draft of 18 `if err != nil` blocks is cut,
/// by the chorus, which gets to its bar first.
#[test]
fn a_function_of_18_error_blocks_is_cut_in_its_third_draft() {
    let drafts = |count: usize| {
        let mut text = LEAD_CONFIG.to_string();
        for draft in 0..count {
            let _ = writeln!(
                text,
                "Draft number {draft} of the function, let me write it out."
            );
            let loaded = "config session token provider client cache index ledger schema cursor \
                          bucket queue lease digest envelope manifest journal socket";
            for name in loaded.split_whitespace() {
                let _ = writeln!(
                    text,
                    "\tif err != nil {{\n\t\treturn nil, fmt.Errorf(\"loading {name}: %w\", err)\n\t}}"
                );
            }
        }
        text
    };
    assert_eq!(rule_of(&drafts(2)), None);
    assert_eq!(peak_of(&drafts(1)).template, 11);
    assert_eq!(peak_of(&drafts(2)).template, 25);
    assert_eq!(rule_of(&drafts(3)), Some(RepeatRule::StaleChorus));
}

/// Boilerplate with the same line over each declaration is, by its words, one
/// fixed line and one template line, and is cut at about the 46th.
#[test]
fn the_same_annotation_over_each_field_is_cut_at_about_the_46th() {
    let fields = |count: usize| {
        let mut text = LEAD_CONFIG.to_string();
        for number in 0..count {
            let _ = writeln!(
                text,
                "@Column(nullable = false)\nprivate final String {};",
                spelled(number)
            );
        }
        text
    };
    assert_eq!(rule_of(&fields(44)), None);
    assert_eq!(rule_of(&fields(48)), Some(RepeatRule::StaleTemplate));
}

/// What a copy can add to a fixed line and still not be read: the two on one
/// line, a line of two known words and a name, a sentence with three holes, or
/// a wholly new line beside the sentence. The length limit ends each.
#[test]
fn a_copy_on_one_line_with_three_holes_or_with_a_wholly_new_line_is_not_read() {
    let not_read = |copy: &dyn Fn(usize) -> String| {
        let text = (0..400).fold(LEAD_GROUNDING.to_string(), |text, number| {
            text + &copy(number)
        });
        assert!(text.len() > 16_000);
        assert_eq!(rule_of(&text), None, "{}", copy(0));
    };
    let fixed = "Wait, the check says 11.";
    not_read(&|number| format!("{fixed} Maybe {} is the sixth one.\n", spelled(number)));
    not_read(&|number| format!("{fixed}\nWhat about {}?\n", spelled(number)));
    not_read(&|number| {
        format!(
            "{fixed}\nMaybe {} is in the {} list of the {} crate.\n",
            spelled(3 * number),
            spelled(3 * number + 1),
            spelled(3 * number + 2)
        )
    });
    not_read(&|number| {
        format!(
            "{fixed}\nMaybe {} is the sixth one.\n{} {} {}.\n",
            spelled(4 * number),
            spelled(4 * number + 1),
            spelled(4 * number + 2),
            spelled(4 * number + 3)
        )
    });
}

/// A loop with a wholly new line in some of its copies is cut much later than
/// one with none, which is accepted: the new line takes one off each
/// sentence's score and off the count of all, and the share of all gets to the
/// bar by what is left. Two pairs a copy with a new line in every copy are cut
/// at about the 165th copy, three at the 86th, and two, three and five
/// sentences taking turns with one in every other copy at about the 330th,
/// the 336th and the 348th.
#[test]
fn a_loop_with_a_wholly_new_line_in_some_copies_is_cut_much_later() {
    let fixed = [
        "Wait, the check says 11.",
        "But I counted 5 plugins.",
        "Let me look again.",
    ];
    let sentences = [
        "Maybe {} is the sixth one.",
        "What about {} being counted too?",
        "Could {} be the extra entry here?",
        "Perhaps the list also holds {} somehow.",
        "I wonder whether {} was added twice.",
    ];
    // `pairs` pairs a copy, the first `turns` sentences taking turns in them,
    // and a new line after every `every`th copy: the copy it is cut in.
    let cut_in = |pairs: usize, turns: usize, every: usize| {
        let mut text = LEAD_GROUNDING.to_string();
        let mut starts = Vec::new();
        for number in 0..450 {
            starts.push(text.len());
            for (part, fixed) in fixed.iter().take(pairs).enumerate() {
                let sentence = pairs * number + part;
                let line = sentences[sentence % turns].replace("{}", &spelled(sentence));
                let _ = writeln!(text, "{fixed}\n{line}");
            }
            if number % every == every - 1 {
                let _ = writeln!(
                    text,
                    "{} {} {}.",
                    spelled(10_000 + 3 * number),
                    spelled(10_001 + 3 * number),
                    spelled(10_002 + 3 * number)
                );
            }
        }
        row_cut(&text, &starts)
    };
    for (pairs, turns, every, at) in [
        (2, 2, 1, 160..=170),
        (3, 3, 1, 83..=89),
        (1, 2, 2, 320..=340),
        (1, 3, 2, 326..=346),
        (1, 5, 2, 338..=358),
    ] {
        let copy = cut_in(pairs, turns, every);
        assert!(
            at.contains(&copy),
            "{pairs} pairs, {turns} sentences: cut in copy {copy}"
        );
    }
}

/// A changing line with fewer than three words said before has no skeleton,
/// so `Maybe lulu-X.` under a fixed line, a new X in each copy, is not read:
/// the length limit ends it.
#[test]
fn a_changing_line_of_one_known_word_is_not_read() {
    let mut text = LEAD_GROUNDING.to_string();
    for number in 0..400 {
        let _ = writeln!(text, "Wait, the check says 11.\nMaybe {}.", spelled(number));
    }
    assert!(text.len() > 16_000);
    assert_eq!(rule_of(&text), None);
    assert_eq!(peak_of(&text).template, 0);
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
