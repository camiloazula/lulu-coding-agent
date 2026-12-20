//! The bar every layer of the thought watch is held to, as a table.
//!
//! - **A negative** (a thought that is not a loop) is never cut, and never
//!   comes near either bar of the meter (`spares.rs`, over the committed
//!   corpus): the run stays at 60 words of its 100, the tally at 150 of its
//!   300.
//! - **A positive** (a loop) is cut within a room of bytes after the loop
//!   began, whatever the size of the pieces the stream comes in: 2,500 where
//!   the run reads it (a hundred words said four times, and the copies it
//!   takes to say them that many times), 8,500 where the tally does (it says
//!   a little that is new in every copy, and the tally has to wait for what
//!   falls away from it). Four rows are held to more room, and say why:
//!   a flood of nothing is the wordless run's and takes its two kilobytes;
//!   a unit of 37 letters is a word of 16 of them at a time; the paraphrase
//!   spiral says something new at most of its seams until a fair share of its
//!   120 rounds has been said; and the restarted list of the recording has
//!   its four passes, the third of which is where it can first be known.

use std::fmt::Write as _;

use super::shapes::{floods, loops, unbroken_runs, Shape, FLOOD_ROOM, RUN_ROOM};
use super::spares::{WORST_RUN, WORST_TALLY};
use super::*;

const THINKING_LOOP: &str =
    include_str!("../../../tests/looping_replies/thinking_paragraph_loop.txt");
const REQ1: &str =
    include_str!("../../../tests/looping_replies/recorded_nemotron_list_restart_req1.txt");
const REQ5: &str =
    include_str!("../../../tests/looping_replies/recorded_nemotron_list_restart_req5.txt");
const BLOCK_2026_11_06: &str = "Actually, the context tells me a lot. Let me look at what I actually did.\n\
    I used `web_fetch` to fetch specific URLs. Let me check the spilled outputs and my actual tool calls.\n\
    Let me be honest about what I did. I didn't actually run searches, I used `web_fetch` to fetch specific URLs.\n";

/// What the restarted list takes, from its third pass.
const RESTARTED_LIST_ROOM: usize = 11_500;

/// The incident's paragraph with a counter in front of each of forty copies,
/// and the byte at which its loop begins.
pub(super) fn counting_incident() -> (String, usize) {
    let lead_end = THINKING_LOOP.find("Let me look").expect("the loop starts");
    let (lead, looped) = THINKING_LOOP.split_at(lead_end);
    let paragraph = &looped[..looped.len() / 8];
    let mut text = lead.to_string();
    for copy in 1..=40 {
        let _ = write!(text, "({copy}) {paragraph}");
    }
    (text, lead_end)
}

/// Every loop of the tests, with its room.
fn positives() -> Vec<Shape> {
    let mut rows = loops();
    rows.extend(unbroken_runs());
    rows.extend(floods());
    let (counting, lead_end) = counting_incident();
    rows.push(Shape::at(
        "the incident paragraph",
        THINKING_LOOP.to_string(),
        0,
        RUN_ROOM,
    ));
    rows.push(Shape::at(
        "the incident paragraph, counting up",
        counting,
        lead_end,
        RUN_ROOM,
    ));
    rows.push(Shape::at(
        "the 2026-11-06 block",
        BLOCK_2026_11_06.repeat(30),
        0,
        RUN_ROOM,
    ));
    rows.push(Shape::at(
        "`- eval` 400 times",
        "- `eval`\n".repeat(400),
        0,
        RUN_ROOM,
    ));
    rows.push(Shape::at(
        "the newline flood",
        "\n".repeat(40_000),
        0,
        FLOOD_ROOM,
    ));
    rows.push(Shape::at(
        "Nemotron req5, the two lines counting up",
        REQ5.to_string(),
        0,
        RUN_ROOM,
    ));
    // The restarted list: counted from the third pass of it.
    let third_pass = REQ1
        .match_indices("1. quiz")
        .nth(2)
        .expect("a third pass")
        .0;
    rows.push(Shape::at(
        "Nemotron req1, the list restarted",
        REQ1.to_string(),
        third_pass,
        RESTARTED_LIST_ROOM,
    ));
    rows
}

/// Every positive is cut, in every piece size, within its room.
#[test]
fn every_loop_is_cut_within_the_bar() {
    let mut late = Vec::new();
    let rows = positives();
    assert_eq!(rows.len(), 57, "{} loops", rows.len());
    for row in rows {
        let (_, fed) = cut_of(&row.text).unwrap_or_else(|| panic!("{}: no cut", row.name));
        let took = fed.saturating_sub(row.loop_at);
        if took > row.room {
            late.push(format!("{}: {took} bytes, room {}", row.name, row.room));
        }
    }
    assert!(late.is_empty(), "{late:#?}");
}

/// The loops that say a little that is new in every copy are the tally's,
/// and the others are not: no loop that the run reads waits for the tally.
#[test]
fn the_loops_that_say_something_new_are_the_tallys() {
    let mut by_tally = 0;
    for row in positives() {
        let (cut, _) = cut_of(&row.text).expect("a cut");
        let tally = cut.rule == RepeatRule::StaleTally;
        assert_eq!(tally, row.is_read_by_the_tally(), "{}: {cut:?}", row.name);
        by_tally += usize::from(tally);
    }
    assert_eq!(by_tally, 13);
}

/// The margin of the negatives against the bars is the policy's own.
#[test]
fn the_margins_are_a_share_of_the_policy() {
    const { assert!(WORST_RUN * 5 <= StalePolicy::THINKING.run_words * 3) };
    const { assert!(WORST_TALLY * 2 <= StalePolicy::THINKING.tally_words) };
}
