//! A reply a model really looped on, kept as a fixture, and the reply watch's
//! blind spot on it; and the thought a model looped on, which the thought
//! watch's two readers cut.
//!
//! The fixtures are the two streams of one reply, recorded on 2026-10-08 with
//! lulu itself (see `looping_replies/README.md`): a numbered list of 400 rare
//! words that the model kept restarting from "1. quiz", and, in the
//! continuation after the length limit, two lines taking turns under a rising
//! number ("N. quickly - rapidly", "N. quickly - fast").
//!
//! KNOWN BLIND SPOT. The watch does not cut either stream, and these tests say
//! so on purpose:
//!
//! - the restarts of the list are separated by prose that is different each
//!   time ("Let me start over...", "Actually..."), so the copies of the list
//!   do not have the same lines between them and no block of lines ever comes
//!   round three times (the lists themselves are word for word the same from
//!   the second restart on: with the same prose each time the watch cuts);
//! - the two alternating lines carry a rising number, so no line is ever said
//!   twice.
//!
//! A rule that read it was tried in the PR that kept the recording, and
//! dropped: it had to compare list items without their numbers, and every
//! version cut legitimate replies (a rota, an answer key, a status per test, a
//! checklist said under several headings, the same tickets in four orders,
//! lists that go round a few texts, bare-title, italic, rule and bold-label
//! headings). A false cut drops the rest of the answer, a blind watch only
//! spends tokens until the length limit. If a change makes the watch cut this
//! reply, these tests fail: decide on purpose, with a look-alike test for each
//! of the cases above, and then change them to pin the cut.

use std::fmt::Write as _;

use crate::run::stream::repetition::RepeatWatch;
use crate::run::stream::thought_watch::ThoughtWatch;
use crate::run::stream::watch_report::RepeatRule;

/// The first stream (the length limit ended it) and the continuation of it.
const REQ1: &str = include_str!("looping_replies/recorded_nemotron_list_restart_req1.txt");
const REQ5: &str = include_str!("looping_replies/recorded_nemotron_list_restart_req5.txt");

/// `text` fed in pieces of `step` bytes (the fixtures are ASCII); where the
/// reply became a loop.
fn loops_at(text: &str, step: usize) -> Option<usize> {
    let mut watch = RepeatWatch::default();
    text.as_bytes()
        .chunks(step)
        .find_map(|piece| watch.feed(std::str::from_utf8(piece).expect("ASCII")))
}

/// The recording is what the README says it is: the first stream starts the
/// list five times, the continuation is the two lines taking turns.
#[test]
fn the_recording_is_the_reply_the_readme_describes() {
    assert_eq!(REQ1.len(), 31_303);
    assert_eq!(REQ5.len(), 6_492);
    assert_eq!(REQ1.matches("1. quiz - a test or assessment").count(), 5);
    assert!(REQ5.starts_with("100. quickly - rapidly\n101. quickly - fast\n"));
    assert!(REQ5.ends_with("400. quickly - fast"));
    // Every line of the continuation is one of the two, in turn (the number
    // is the only thing that changes; `387.` is said twice).
    let texts: Vec<&str> = REQ5
        .lines()
        .map(|line| line.split_once(". ").expect("an item").1)
        .collect();
    assert!(texts
        .iter()
        .all(|text| matches!(*text, "quickly - rapidly" | "quickly - fast")));
    assert!(texts.windows(2).all(|pair| pair[0] != pair[1]));
}

/// KNOWN BLIND SPOT: the first stream is not cut, whole or in pieces.
#[test]
fn known_blind_spot_the_restarted_list_is_not_cut() {
    for step in [REQ1.len(), 1_000, 64, 1] {
        assert_eq!(loops_at(REQ1, step), None, "pieces of {step}");
    }
}

/// KNOWN BLIND SPOT: the continuation is not cut, on its own or read as the
/// continuation of the first stream.
#[test]
fn known_blind_spot_the_counting_of_two_lines_is_not_cut() {
    for step in [REQ5.len(), 100, 3] {
        assert_eq!(loops_at(REQ5, step), None, "pieces of {step}");
    }
    let mut watch = RepeatWatch::after(REQ1);
    assert_eq!(watch.feed(REQ5), None);
}

/// A thought a model looped on, written to the shape of one that was
/// (`looping_replies/README.md`): a lead paragraph and one paragraph eight
/// times over, a blank line after each copy.
const THINKING_LOOP: &str = include_str!("looping_replies/thinking_paragraph_loop.txt");

/// The looping paragraph and the lead before it, as the fixture has them.
fn thinking_loop_parts() -> (&'static str, &'static str) {
    let lead_end = THINKING_LOOP.find("Let me look").expect("the loop starts");
    let (lead, loop_text) = THINKING_LOOP.split_at(lead_end);
    let paragraph = &loop_text[..loop_text.len() / 8];
    assert_eq!(paragraph.repeat(8), loop_text, "eight whole copies");
    (lead, paragraph)
}

/// Where the watch fires on `text` fed in pieces of `step` bytes: the bytes
/// fed so far and what it says to keep.
fn fires_at(text: &str, step: usize) -> Option<(usize, usize)> {
    let mut watch = RepeatWatch::default();
    let mut fed = 0;
    for piece in text.as_bytes().chunks(step) {
        fed += piece.len();
        if let Some(keep) = watch.feed(std::str::from_utf8(piece).expect("ASCII")) {
            return Some((fed, keep));
        }
    }
    None
}

/// The paragraph loop of a thought is a loop to the watch at the third copy,
/// fed whole or in any pieces, and what it keeps is the lead and the first
/// copy.
#[test]
fn a_thought_whose_paragraph_comes_round_is_cut_at_the_third_copy() {
    let (lead, paragraph) = thinking_loop_parts();
    assert!(paragraph.trim().len() > 60, "a line the watch can count");
    let third_copy_ends = lead.len() + 3 * paragraph.len();
    for step in [THINKING_LOOP.len(), 64, 7, 1] {
        let (fed, keep) =
            fires_at(THINKING_LOOP, step).unwrap_or_else(|| panic!("no cut, pieces of {step}"));
        assert!(
            fed <= third_copy_ends + step,
            "pieces of {step}: fired after {fed} bytes, third copy ends at {third_copy_ends}"
        );
        if step < paragraph.len() {
            assert!(
                fed < lead.len() + 4 * paragraph.len(),
                "pieces of {step}: fired after {fed} bytes, before the fourth copy ends"
            );
        }
        assert_eq!(keep, lead.len() + paragraph.len(), "pieces of {step}");
    }
}

/// The same paragraph said as sentences joined by spaces (one line, no blank
/// line between the copies) is a loop too: the copies are one long line said
/// six times (the search of an unended line steps every few bytes, so a loop is
/// found once it has run a little past its fifth copy).
#[test]
fn a_thought_that_says_its_paragraph_on_one_line_is_cut_too() {
    let (_, paragraph) = thinking_loop_parts();
    let line = paragraph.trim().replace('\n', " ");
    let text = format!(
        "Looking at the tool layer. {}",
        format!("{line} ").repeat(6)
    );
    for step in [text.len(), 64, 7, 1] {
        assert!(fires_at(&text, step).is_some(), "pieces of {step}");
    }
}

/// The thought of the incident with a counter that rises with each copy.
fn counting_thought() -> (String, usize) {
    let (lead, paragraph) = thinking_loop_parts();
    let mut text = lead.to_string();
    for copy in 1..=40 {
        let _ = write!(text, "({copy}) {paragraph}");
    }
    (text, lead.len())
}

/// KNOWN BLIND SPOT of the exact rule, which is the reply's: a counter that
/// rises with each copy keeps every line different, so no block of lines
/// comes round. (A thought has a second reader, the stale meter, which cuts
/// it: `a_thought_whose_copies_count_up_is_cut_by_the_stale_meter`.)
#[test]
fn known_blind_spot_the_exact_rule_does_not_cut_copies_that_count_up() {
    let (text, _) = counting_thought();
    for step in [text.len(), 64, 7] {
        assert_eq!(fires_at(&text, step), None, "pieces of {step}");
    }
}

/// A thought whose copies count up is cut by the thought watch's stale
/// meter (its streak: a hundred words said four times already), in any pieces
/// and at the same place: the words are the same, whatever the number.
#[test]
fn a_thought_whose_copies_count_up_is_cut_by_the_stale_meter() {
    let (text, lead) = counting_thought();
    let cut_at = |step: usize| {
        let mut watch = ThoughtWatch::new();
        let mut fed = 0;
        for piece in text.as_bytes().chunks(step) {
            fed += piece.len();
            let piece = std::str::from_utf8(piece).expect("ASCII");
            if let Some(keep) = watch.feed(piece) {
                return Some((keep, fed, watch.fired().map(|hit| hit.rule)));
            }
        }
        None
    };
    let (keep, fed, rule) = cut_at(1).expect("a cut");
    assert_eq!(rule, Some(RepeatRule::StaleStreak));
    assert!(keep >= lead && keep < fed, "kept {keep} of {fed}");
    // (The loop began at once, and it takes the streak's hundred words, said
    // four times already, to know it.)
    assert!(fed < text.len() / 2, "cut after {fed} of {}", text.len());
    for step in [text.len(), 64, 7] {
        let (same, at, _) = cut_at(step).unwrap_or_else(|| panic!("no cut, pieces of {step}"));
        assert_eq!(same, keep, "pieces of {step}");
        assert!(
            at >= fed && at < fed + step,
            "pieces of {step}: {at} for {fed}"
        );
    }
}
