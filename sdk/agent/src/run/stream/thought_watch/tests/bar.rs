//! The bar every layer of the thought watch is held to, as a table.
//!
//! - **A negative** (a thought that is not a loop) is never cut, and the
//!   share of its latest words that are stale never passes
//!   [`WORST_NEGATIVE_PERCENT`]: the meter fires at 80, so a thought it
//!   would spare is at least a quarter below the line.
//! - **A positive** (a loop) is cut within [`FIRE_WITHIN`] bytes of its
//!   start: its first copy's, or where one copy is more than
//!   [`LONG_COPY`] bytes, its third copy's (a meter that reads what is said
//!   for the third time cannot know a longer loop earlier).
//!
//! Two rows are held to more room, and say why. A flood of nothing is the
//! wordless run's and takes its two kilobytes. A paraphrase spiral, each
//! round of which picks one of five phrasings of each of three ideas, says
//! something new at most of its seams until a fair share of the 125 rounds
//! has been said; the meter has to wait for those.

use std::fmt::Write as _;

use super::shapes::{floods, missed, Shape};
use super::spares::{constructed, fixture_thoughts, repo_files, WORST_NEGATIVE_PERCENT};
use super::*;

/// How far into a loop it is cut at the latest, in bytes.
const FIRE_WITHIN: usize = 1_500;

/// What a flood of nothing takes: the run, and the character that ends it.
const FLOOD_WITHIN: usize = 2048 + 4;

/// What the paraphrase spiral takes (measured: 3,148 bytes).
const SPIRAL_WITHIN: usize = 3_500;

const THINKING_LOOP: &str =
    include_str!("../../../tests/looping_replies/thinking_paragraph_loop.txt");
const REQ1: &str =
    include_str!("../../../tests/looping_replies/recorded_nemotron_list_restart_req1.txt");
const REQ5: &str =
    include_str!("../../../tests/looping_replies/recorded_nemotron_list_restart_req5.txt");
const BLOCK_2026_11_06: &str = "Actually, the context tells me a lot. Let me look at what I actually did.\n\
    I used `web_fetch` to fetch specific URLs. Let me check the spilled outputs and my actual tool calls.\n\
    Let me be honest about what I did. I didn't actually run searches, I used `web_fetch` to fetch specific URLs.\n";

/// A loop, where it is counted from, and how soon it has to be cut.
struct Positive {
    name: String,
    text: String,
    from: usize,
    within: usize,
}

impl Positive {
    fn of(shape: Shape, within: usize) -> Self {
        Self {
            from: shape.counted_from(),
            name: shape.name,
            text: shape.text,
            within,
        }
    }

    fn at_start(name: &str, text: String, within: usize) -> Self {
        Self {
            name: name.to_string(),
            text,
            from: 0,
            within,
        }
    }
}

/// Every loop of the tests, with its room.
fn positives() -> Vec<Positive> {
    let mut rows: Vec<Positive> = missed()
        .into_iter()
        .map(|shape| {
            let within = if shape.name == "a paraphrase spiral" {
                SPIRAL_WITHIN
            } else {
                FIRE_WITHIN
            };
            Positive::of(shape, within)
        })
        .collect();
    rows.extend(
        floods()
            .into_iter()
            .map(|shape| Positive::of(shape, FLOOD_WITHIN)),
    );
    let lead_end = THINKING_LOOP.find("Let me look").expect("the loop starts");
    let (incident_lead, looped) = THINKING_LOOP.split_at(lead_end);
    let paragraph = &looped[..looped.len() / 8];
    let mut counting = incident_lead.to_string();
    for copy in 1..=40 {
        let _ = write!(counting, "({copy}) {paragraph}");
    }
    // The recorded loops that begin the thought: counted from the
    // 400th word, which a meter has to wait for, where the exact rule does
    // not (the paragraph and the block are its own).
    let floor = floor_byte(&counting);
    rows.push(Positive::at_start(
        "the incident paragraph",
        THINKING_LOOP.to_string(),
        FIRE_WITHIN,
    ));
    rows.push(Positive {
        from: floor,
        ..Positive::at_start("the incident paragraph, counting up", counting, FIRE_WITHIN)
    });
    rows.push(Positive::at_start(
        "the 2026-11-06 block",
        BLOCK_2026_11_06.repeat(30),
        FIRE_WITHIN,
    ));
    rows.push(Positive::at_start(
        "`- eval` 400 times",
        "- `eval`\n".repeat(400),
        FIRE_WITHIN,
    ));
    rows.push(Positive::at_start(
        "the newline flood",
        "\n".repeat(40_000),
        FLOOD_WITHIN,
    ));
    let floor = floor_byte(REQ5);
    rows.push(Positive {
        from: floor,
        ..Positive::at_start(
            "Nemotron req5, the two lines counting up",
            REQ5.to_string(),
            FIRE_WITHIN,
        )
    });
    // The restarted list: counted from the third pass of it.
    let third_pass = REQ1
        .match_indices("1. quiz")
        .nth(2)
        .expect("a third pass")
        .0;
    rows.push(Positive {
        from: third_pass,
        ..Positive::at_start(
            "Nemotron req1, the list restarted",
            REQ1.to_string(),
            FIRE_WITHIN,
        )
    });
    rows
}

/// The byte at which `text` has said as many words as the meter's floor.
fn floor_byte(text: &str) -> usize {
    let mut meter = StaleMeter::new(StalePolicy::THINKING);
    let mut fed = 0;
    for piece in pieces(text, 1) {
        fed += piece.len();
        // (A word ends with the character after it.)
        let _ = meter.feed(piece);
        if meter.words() >= StalePolicy::THINKING.min_words {
            return fed;
        }
    }
    panic!("the text has fewer words than the floor")
}

/// Every positive is cut, in every piece size, within its room.
#[test]
fn every_loop_is_cut_within_the_bar() {
    let mut late = Vec::new();
    for row in positives() {
        let (_, fed) = cut_of(&row.text).unwrap_or_else(|| panic!("{}: no cut", row.name));
        let took = fed.saturating_sub(row.from);
        if took > row.within {
            late.push(format!("{}: {took} bytes, room {}", row.name, row.within));
        }
    }
    assert!(late.is_empty(), "{late:#?}");
}

/// Every corpus of thoughts that are not loops, its worst share of stale
/// words, and the line it must stay under.
#[test]
fn the_worst_negative_of_every_corpus_stays_under_the_line() {
    let worst = |texts: Vec<String>| texts.iter().map(|text| peak_of(text)).max().unwrap_or(0);
    let fixtures = worst(
        fixture_thoughts()
            .into_iter()
            .map(|(_, text)| text)
            .collect(),
    );
    let shapes = worst(constructed().into_iter().map(|(_, text)| text).collect());
    let markdown = worst(
        repo_files("md")
            .iter()
            .filter(|path| {
                !path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("THIRD-PARTY-NOTICES"))
            })
            .map(|path| std::fs::read_to_string(path).unwrap_or_default())
            .collect(),
    );
    let table = [
        ("the engine fixtures' thoughts", fixtures),
        ("lists, quotes and walks", shapes),
        ("the repository's markdown", markdown),
    ];
    for (corpus, percent) in table {
        assert!(
            percent <= WORST_NEGATIVE_PERCENT,
            "{corpus}: {percent}% stale, the line is {WORST_NEGATIVE_PERCENT}%\n{table:?}"
        );
    }
    // The margin against the meter's own line.
    const { assert!(StalePolicy::THINKING.percent * 3 >= WORST_NEGATIVE_PERCENT * 4) };
}
