//! A reply a model really looped on, kept as a fixture (#321), and the repeat
//! watch's blind spot on it.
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

use crate::runtime::repetition::RepeatWatch;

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
