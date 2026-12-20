//! Thoughts that loop, and the watch cuts: each in pieces of 1, 3, 7 and 64
//! characters and whole, with the same cut, the same rule and the byte the
//! thought is kept up to.

use super::shapes::{floods, missed};
use std::fmt::Write as _;

use super::*;

/// The lead of a thought that begins to loop, and the fixtures of
/// `looping_replies/` fed as thoughts.
const THINKING_LOOP: &str =
    include_str!("../../../tests/looping_replies/thinking_paragraph_loop.txt");
const REQ1: &str =
    include_str!("../../../tests/looping_replies/recorded_nemotron_list_restart_req1.txt");
const REQ5: &str =
    include_str!("../../../tests/looping_replies/recorded_nemotron_list_restart_req5.txt");

/// The sentences the 2026-11-06 session's model said again and again.
const BLOCK_2026_11_06: &str = "Actually, the context tells me a lot. Let me look at what I actually did.\n\
    I used `web_fetch` to fetch specific URLs. Let me check the spilled outputs and my actual tool calls.\n\
    Let me be honest about what I did. I didn't actually run searches, I used `web_fetch` to fetch specific URLs.\n";

/// Every shape the exact rule missed is a loop to the watch, whatever the
/// size of the pieces, and what is kept is a place inside the loop's first
/// copies, never in what stood before it.
#[test]
fn every_shape_the_exact_rule_missed_is_cut() {
    for shape in missed() {
        let (cut, fed) = cut_of(&shape.text).unwrap_or_else(|| panic!("{}: no cut", shape.name));
        assert!(
            cut.keep >= shape.loop_at && cut.keep < fed,
            "{}: kept {} of a loop that began at {}, cut at {fed}",
            shape.name,
            cut.keep,
            shape.loop_at
        );
    }
}

/// A flood of one thing with no letter or digit in it is cut at two
/// kilobytes of it, by the wordless run, and what is kept is what stood before the flood
/// (the lead's own last full stop and space are part of the run).
#[test]
fn a_flood_of_nothing_is_cut_where_it_began() {
    for shape in floods() {
        let (cut, fed) = cut_of(&shape.text).unwrap_or_else(|| panic!("{}: no cut", shape.name));
        // The run has no letter or digit: it takes in the lead's last full
        // stop and space, so it is the wordless run that reaches the two
        // kilobytes first, even for whitespace.
        let before = &shape.text[..shape.loop_at];
        let from = before
            .trim_end_matches(|ch: char| !ch.is_alphanumeric())
            .len();
        assert_eq!(cut.rule, RepeatRule::Wordless, "{}", shape.name);
        assert_eq!(cut.keep, from, "{}", shape.name);
        assert!(
            fed - from <= 2048 + 3,
            "{}: cut after {fed}, the run began at {from}",
            shape.name
        );
    }
}

/// The incident's thought: one paragraph, eight times. The exact rule is
/// the one that cuts it, at the third copy, as before.
#[test]
fn the_incident_paragraph_is_cut_at_its_third_copy_by_the_exact_rule() {
    let lead_end = THINKING_LOOP.find("Let me look").expect("the loop starts");
    let paragraph = (THINKING_LOOP.len() - lead_end) / 8;
    let (cut, fed) = cut_of(THINKING_LOOP).expect("a cut");
    assert_eq!(cut.rule, RepeatRule::Paragraph);
    assert_eq!(cut.keep, lead_end + paragraph);
    // (The third copy is read as far as its last line; its blank line is not
    // waited for.)
    let third_copy_ends = lead_end + 3 * paragraph;
    assert!(
        (third_copy_ends - 2..=third_copy_ends).contains(&fed),
        "cut after {fed}"
    );
}

/// The same thought with a counter in front of each copy has no copy the
/// exact rule can count: the stale meter cuts it, once the thought has
/// said four hundred words.
#[test]
fn the_incident_paragraph_with_a_counter_is_cut_by_the_meter() {
    let lead_end = THINKING_LOOP.find("Let me look").expect("the loop starts");
    let (lead, looped) = THINKING_LOOP.split_at(lead_end);
    let paragraph = &looped[..looped.len() / 8];
    let mut text = lead.to_string();
    for copy in 1..=40 {
        let _ = write!(text, "({copy}) {paragraph}");
    }
    let (cut, fed) = cut_of(&text).expect("a cut");
    assert_eq!(cut.rule, RepeatRule::Stale);
    assert!(cut.keep >= lead.len() && cut.keep < fed);
    // The loop begins at once, so it is the floor that is waited for: the
    // four hundredth word comes about two kilobytes in.
    assert!((1_800..2_200).contains(&fed), "cut after {fed}");
}

/// The 2026-11-06 block, and the one-word loop of session 1ead766d, are the
/// exact rule's, and are cut as before (the same copies, the same place).
#[test]
fn the_recorded_sessions_loops_are_cut_by_the_exact_rule() {
    let (cut, fed) = cut_of(&BLOCK_2026_11_06.repeat(30)).expect("a cut");
    assert_eq!(cut.rule, RepeatRule::Paragraph);
    let block = BLOCK_2026_11_06.len();
    assert_eq!(cut.keep, block);
    // (At the third copy of its second line, the one that counts.)
    assert!((2 * block..3 * block).contains(&fed), "cut after {fed}");

    let (cut, fed) = cut_of(&"- `eval`\n".repeat(400)).expect("a cut");
    assert_eq!(cut.rule, RepeatRule::ShortBlock);
    assert_eq!(fed, 100 * "- `eval`\n".len());
    assert_eq!(cut.keep, "- `eval`\n".len());

    let (cut, fed) = cut_of(&"\n".repeat(40_000)).expect("a cut");
    assert_eq!(cut.rule, RepeatRule::BlankRun);
    assert_eq!((cut.keep, fed), (0, 2048));
}

/// The recording of Nemotron's looping reply, fed as a thought, is cut: the
/// restarted list by the meter in the third pass of it (no reply rule reads
/// it), and the two lines taking turns under a rising number by the meter
/// once the thought has said four hundred words.
#[test]
fn the_recorded_nemotron_loops_are_cut_when_they_are_thoughts() {
    let (cut, fed) = cut_of(REQ1).expect("a cut");
    assert_eq!(cut.rule, RepeatRule::Stale);
    // The list starts again from "1. quiz" at these bytes; the meter waits
    // for the third pass.
    let third_pass = REQ1
        .match_indices("1. quiz")
        .nth(2)
        .expect("a third pass")
        .0;
    assert!(cut.keep >= third_pass - 600, "kept {}", cut.keep);
    assert!(
        fed - third_pass < 1500,
        "cut after {fed}, third pass at {third_pass}"
    );

    let (cut, fed) = cut_of(REQ5).expect("a cut");
    assert_eq!(cut.rule, RepeatRule::Stale);
    assert!(fed < 3_200, "cut after {fed}");
    assert!(cut.keep < fed);
}

/// A thought that is cut says where the loop began: the first byte of the
/// stale stretch, not where the meter noticed.
#[test]
fn the_kept_part_ends_where_the_stale_stretch_began() {
    let shape = missed().into_iter().next().expect("a shape");
    let (cut, fed) = cut_of(&shape.text).expect("a cut");
    assert!(cut.keep >= shape.third_at - 80, "kept {}", cut.keep);
    assert!(cut.keep < fed - 200, "kept {}, cut at {fed}", cut.keep);
}

/// What does not decide by words does not wait for them: a flood of nothing
/// is cut at two kilobytes, even when it follows a lead no longer than a line.
#[test]
fn a_flood_after_a_short_lead_is_cut_without_the_word_floor() {
    let (cut, fed) = cut_of(&format!("Okay.\n{}", "*".repeat(5000))).expect("a cut");
    assert_eq!(cut.rule, RepeatRule::Wordless);
    // (The run takes in the full stop before it.)
    assert_eq!(cut.keep, 4);
    assert_eq!(fed, 4 + 2048);
}

/// The meter keeps its floor: a loop in a thought that has not said four
/// hundred words is not cut by it, however stale the words are.
#[test]
fn a_short_thought_is_not_cut_by_the_meter_whatever_it_says() {
    let text: String = (1..=25)
        .map(|copy| format!("({copy}) Let me check the file once more and then the next one.\n\n"))
        .collect::<Vec<String>>()
        .concat();
    assert!(text.split_whitespace().count() < 400);
    for step in [1, 7, text.len()] {
        assert_eq!(cut_in_pieces(&text, step), None, "pieces of {step}");
    }
    assert!(
        peak_of(&text) >= 80,
        "it is as stale as a loop: {}",
        peak_of(&text)
    );
}
