//! The loops the template bar reads: one fixed line and one line that is the
//! same sentence with a new name, path, number or phrase of new words in it,
//! also as two pairs a copy, as fixed lines taking turns and as sentences
//! taking turns. The chorus
//! adds one for the fixed line and takes one for the new one, so its score
//! stays where it is however long the loop goes on
//! (`docs/design/engines.md`, "A thought that repeats itself is stopped
//! before its limit").
//!
//! Each is a lead of real prose and then the loop, which runs to at least
//! 16 KB with no name coming round.

use std::fmt::Write as _;

use super::chorus::fresh;
use super::shapes::{Shape, LEAD_GROUNDING, LEAD_ZH};
use super::*;

/// How far into its loop a copy of one fixed line and one template line is
/// cut at the latest: the seventh copy is the first whose new line is a
/// template line, and the bar is 40 of one sentence, so the cut is in the 46th
/// copy.
const TEMPLATE_ROOM: usize = 4_600;

const FIXED: &str = "The check says 11 but I see 5.";
const SECOND: &str = "But I counted the plugins twice.";
const THIRD: &str = "Let me look at the list again.";

/// Every loop the template bar reads.
pub(super) fn template_loops() -> Vec<Shape> {
    let lead = LEAD_GROUNDING;
    vec![
        Shape::looped(
            "2 lines: a fixed one and a new name",
            lead,
            150,
            TEMPLATE_ROOM,
            |number| format!("{FIXED}\nMaybe lulu-{} is the sixth one.\n", fresh(number)),
        ),
        Shape::looped(
            "2 lines: a fixed one and a new path",
            lead,
            150,
            TEMPLATE_ROOM,
            |number| {
                format!(
                    "{FIXED}\nMaybe the grep also matched capabilities/{}/src/{}.rs.\n",
                    fresh(number),
                    fresh(number + 7)
                )
            },
        ),
        Shape::looped(
            "2 lines: a fixed one and a new number",
            lead,
            150,
            TEMPLATE_ROOM,
            |number| format!("{FIXED}\nMaybe the real count is {}.\n", 17 + number * 37),
        ),
        Shape::looped(
            "2 lines: a fixed one and a new phrase",
            lead,
            150,
            TEMPLATE_ROOM,
            |number| {
                format!(
                    "{FIXED}\nMaybe it also counts the {} {}.\n",
                    fresh(2 * number),
                    fresh(2 * number + 1)
                )
            },
        ),
        Shape::looped(
            "2 lines in Chinese: a fixed one and a new English name",
            LEAD_ZH,
            150,
            TEMPLATE_ROOM,
            |number| {
                format!(
                    "检查说有 11 处，可是我只看到 5 个。\n也许 lulu-{} 是第六个。\n",
                    fresh(number)
                )
            },
        ),
    ]
}

/// A line that is the sentence said before with a new name in it.
fn sixth(name: &str) -> String {
    format!("Maybe lulu-{name} is the sixth one.")
}

/// The sentences that take turns under one fixed line, each with its new name.
const SENTENCES: [&str; 5] = [
    "Maybe {} is the sixth one.",
    "What about {} being counted too?",
    "Could {} be the extra entry here?",
    "Perhaps the list also holds {} somehow.",
    "I wonder whether {} was added twice.",
];

/// A loop in which the first `turns` of [`SENTENCES`] take turns under one
/// fixed line.
fn sentences_taking_turns(name: &str, turns: usize, room: usize) -> Shape {
    Shape::looped(name, LEAD_GROUNDING, 200, room, move |number| {
        format!(
            "{FIXED}\n{}\n",
            SENTENCES[number % turns].replace("{}", &fresh(number))
        )
    })
}

/// The loops of more than one sentence or fixed line: a copy of two pairs
/// gives each sentence one, fixed lines that take turns are no matter to a
/// sentence, and sentences that take turns are each counted alone, so they are
/// cut later, five of them by the share of all.
pub(super) fn turning_template_loops() -> Vec<Shape> {
    let lead = LEAD_GROUNDING;
    let turns = |fixed: &'static [&'static str]| {
        move |number: usize| {
            format!(
                "{}\n{}\n",
                fixed[number % fixed.len()],
                sixth(&fresh(number))
            )
        }
    };
    vec![
        Shape::looped("two pairs a copy", lead, 150, 6_500, |number| {
            format!(
                "{FIXED}\n{}\n{SECOND}\nOr maybe lulu-{} is it then.\n",
                sixth(&fresh(2 * number)),
                fresh(2 * number + 1)
            )
        }),
        Shape::looped(
            "two fixed lines taking turns",
            lead,
            150,
            TEMPLATE_ROOM,
            turns(&[FIXED, SECOND]),
        ),
        Shape::looped(
            "three fixed lines taking turns",
            lead,
            150,
            TEMPLATE_ROOM,
            turns(&[FIXED, SECOND, THIRD]),
        ),
        sentences_taking_turns("two sentences taking turns", 2, 6_200),
        sentences_taking_turns("three sentences taking turns", 3, 9_500),
        sentences_taking_turns("five sentences taking turns", 5, 11_000),
    ]
}

/// The turning loops are cut too, by the template bar, and inside their room.
#[test]
fn a_copy_of_two_pairs_and_lines_that_take_turns_are_cut_by_the_template_bar() {
    for shape in turning_template_loops() {
        let (cut, fed) = cut_of(&shape.text).unwrap_or_else(|| panic!("{}: no cut", shape.name));
        assert_eq!(cut.rule, RepeatRule::StaleTemplate, "{}", shape.name);
        let took = fed - shape.loop_at;
        assert!(took <= shape.room, "{}: cut after {took}", shape.name);
        assert!(took > TEMPLATE_ROOM / 2, "{}: cut after {took}", shape.name);
    }
}

/// A loop that follows a walk of 30 rows, with another fixed line and the
/// same sentence or another, is counted from its own start: what is kept
/// holds the whole walk, and the loop is cut as soon as with no walk.
#[test]
fn a_loop_after_a_walk_is_counted_from_its_own_start() {
    let walked = (0..30).fold(LEAD_GROUNDING.to_string(), |mut text, row| {
        let _ = writeln!(
            text,
            "Now let me look at {}.\nNo retry budget here.",
            fresh(500 + row)
        );
        text
    });
    let shape = Shape::looped("after a walk", &walked, 150, TEMPLATE_ROOM, |number| {
        format!("{FIXED}\n{}\n", sixth(&fresh(number)))
    });
    assert_eq!(cut_of(&walked), None);
    let (cut, fed) = cut_of(&shape.text).expect("a loop");
    assert_eq!(cut.rule, RepeatRule::StaleTemplate);
    assert!(cut.keep >= shape.loop_at, "kept {}", cut.keep);
    let took = fed - shape.loop_at;
    assert!(took <= shape.room, "cut after {took}");
}

/// A loop of one fixed line and one template line is the template bar's: the
/// cut says so, with the bar's 40 lines and the bytes since the score rose
/// from nothing, and the chorus is nowhere near its own bar.
#[test]
fn a_fixed_line_and_a_template_line_are_cut_by_the_template_bar() {
    for shape in template_loops() {
        let mut watch = ThoughtWatch::new();
        let keep = pieces(&shape.text, 61)
            .into_iter()
            .find_map(|piece| watch.feed(piece))
            .unwrap_or_else(|| panic!("{}: no cut", shape.name));
        let hit = watch.fired().expect("a layer decided");
        assert_eq!(hit.rule, RepeatRule::StaleTemplate, "{}", shape.name);
        assert_eq!(hit.copies, 40, "{}: {hit:?}", shape.name);
        assert!(
            keep >= shape.loop_at && hit.period > 0,
            "{}: kept {keep}, {hit:?}",
            shape.name
        );
        let peak = watch.view().stale.expect("a peak");
        assert!(
            peak.template >= 40 && peak.template_at >= keep && peak.chorus < 10,
            "{}: {peak:?}",
            shape.name
        );
    }
}
