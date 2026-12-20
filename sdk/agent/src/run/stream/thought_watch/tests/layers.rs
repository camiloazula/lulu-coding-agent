//! How the three layers of the watch work together: which decides when two
//! could, what is read once a call has begun, and what the watch reports.

use std::fmt::Write as _;

use super::shapes::LEAD_GROUNDING;
use super::*;

const SHORT: &str = "Wait, the check says 11.\nBut I counted 5 plugins.\nLet me look again.\n";

/// A counter loop of `copies` copies after a lead: no exact rule reads it.
fn counting_loop(copies: usize) -> String {
    let mut text = LEAD_GROUNDING.to_string();
    for copy in 1..=copies {
        let _ = writeln!(text, "Attempt {copy}: {SHORT}");
    }
    text
}

/// Where two layers could decide, the one whose deciding character comes
/// first does, and the same in any pieces: a counter loop and then a flood
/// is the meter's; a flood and then a counter loop is the wordless run's.
#[test]
fn the_layer_that_decides_first_decides() {
    let counting = counting_loop(40);
    let flood = "*".repeat(5000);
    let (cut, _) = cut_of(&format!("{counting}{flood}")).expect("a cut");
    assert_eq!(cut.rule, RepeatRule::StaleStreak);
    let (cut, _) = cut_of(&format!("{LEAD_GROUNDING}{flood}{}", counting_loop(40))).expect("a cut");
    assert_eq!(cut.rule, RepeatRule::Wordless);
}

/// The exact rule and the wordless run on whitespace decide at the same
/// character: the exact rule is the one named.
#[test]
fn the_exact_rule_wins_a_tie() {
    let (cut, fed) = cut_of(&"\n".repeat(5000)).expect("a cut");
    assert_eq!(cut.rule, RepeatRule::BlankRun);
    assert_eq!(fed, 2048);
}

/// Once the model has begun a call the exact rule is not read, and the
/// meter and the wordless run still are: a thought that goes on looping
/// after a call began is cut, one that quotes itself is not.
#[test]
fn after_a_call_began_the_meter_and_the_wordless_run_read_on() {
    let block = format!("{SHORT}\n");
    let mut watch = ThoughtWatch::new();
    watch.call_began();
    // Three copies of a block, which the exact rule would cut.
    for _ in 0..4 {
        assert_eq!(watch.feed(&block), None);
    }
    let counting = counting_loop(40);
    let cut = pieces(&counting, 61)
        .into_iter()
        .find_map(|piece| watch.feed(piece));
    assert!(cut.is_some());
    assert_eq!(
        watch.fired().map(|hit| hit.rule),
        Some(RepeatRule::StaleStreak)
    );

    let mut watch = ThoughtWatch::new();
    watch.call_began();
    assert!(watch.feed(&"-".repeat(3000)).is_some());
    assert_eq!(
        watch.fired().map(|hit| hit.rule),
        Some(RepeatRule::Wordless)
    );
}

/// What a cut says of itself: the rule, how many bytes the stale stretch
/// spans, how many words the bar counted (a hundred, the streak's bar); the
/// wordless run's length.
#[test]
fn a_cut_names_its_rule_and_what_it_saw() {
    let mut watch = ThoughtWatch::new();
    let counting = counting_loop(40);
    let keep = pieces(&counting, 61)
        .into_iter()
        .find_map(|piece| watch.feed(piece));
    let hit = watch.fired().expect("a layer decided");
    assert_eq!(hit.rule, RepeatRule::StaleStreak);
    assert_eq!(hit.copies, 100, "{hit:?}");
    assert!(hit.period > 0 && keep.is_some_and(|keep| keep + hit.period <= counting.len()));

    let mut watch = ThoughtWatch::new();
    assert_eq!(watch.feed(&format!("ok {}", ".".repeat(3000))), Some(2));
    let hit = watch.fired().expect("a layer decided");
    assert_eq!(
        (hit.rule, hit.period, hit.copies),
        (RepeatRule::Wordless, 2048, 1)
    );
}

/// What the thought's report shows: what the meter's three bars counted at
/// most, and where, and the exact watch's view as before (here, that a tool
/// call written as text switched it off while the meter kept reading).
#[test]
fn the_view_holds_the_exact_watchs_and_the_meters_peak() {
    let mut watch = ThoughtWatch::new();
    let opener = format!("{LEAD_GROUNDING}I could write <tool_call> here.\n");
    assert_eq!(watch.feed(&opener), None);
    let view = watch.view();
    assert_eq!(view.stale, None, "nothing was said twice");
    assert_eq!(
        view.off.map(|off| off.why),
        Some(crate::run::stream::watch_report::WatchOffWhy::ToolCallText)
    );
    let counting = counting_loop(40);
    let _ = pieces(&counting, 61)
        .into_iter()
        .find_map(|piece| watch.feed(piece));
    assert!(watch.view().stale.is_some_and(|peak| peak.streak >= 100));
}

/// A cut of the chorus says how many lines the score had (the bar, 35) and
/// the bytes since the score last rose from nothing, and the view holds the
/// chorus's peak with the others'.
#[test]
fn a_cut_by_the_chorus_names_its_lines_and_the_view_holds_its_peak() {
    let mut text = LEAD_GROUNDING.to_string();
    for number in 0..200 {
        let name = char::from(b'a' + u8::try_from(number % 26).expect("a letter"));
        let _ = write!(
            text,
            "{SHORT}Maybe it is lulu{name}{} too.\n\n",
            number / 26
        );
    }
    let mut watch = ThoughtWatch::new();
    let keep = pieces(&text, 61)
        .into_iter()
        .find_map(|piece| watch.feed(piece))
        .expect("a cut");
    let hit = watch.fired().expect("a layer decided");
    assert_eq!(hit.rule, RepeatRule::StaleChorus);
    assert_eq!(hit.copies, 35, "{hit:?}");
    assert!(keep >= LEAD_GROUNDING.len() && hit.period > 0, "{hit:?}");
    let peak = watch.view().stale.expect("a peak");
    assert!(peak.chorus >= 35 && peak.chorus_at >= keep, "{peak:?}");
}
