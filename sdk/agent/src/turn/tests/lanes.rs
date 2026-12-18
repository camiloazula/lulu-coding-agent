//! A turn's four lanes of time (`Lanes::of`): recorded events in on a
//! held clock, bars out, each in its lane and its tone.

use super::support::{
    ask_bash, end_ok, request_end, request_start, start_bash, start_read, stopped, text_delta,
    thinking, Held,
};
use crate::turn::trace::{Bar, BarTone, Lanes, NodeKind, TraceTurn, Track};
use crate::AgentEvent;

fn of(lanes: &Lanes, track: Track) -> Vec<(u64, u64, BarTone)> {
    lanes
        .bars
        .iter()
        .filter(|bar| bar.track == track)
        .map(|bar| (bar.began_ms, bar.took_ms, bar.tone))
        .collect()
}

fn done_turn(held: &mut Held, ms: u64) {
    held.on(
        ms,
        &AgentEvent::Done {
            input_tokens: 10,
            output_tokens: 10,
        },
    );
    held.on(ms, &AgentEvent::TurnIdle);
}

/// A request that thought and then wrote is two bars, split where its text
/// began; your message is a mark at the turn's start.
#[test]
fn a_request_thinks_then_writes() {
    let mut held = Held::new();
    held.begin(0, "explain");
    held.on(10, &request_start(1));
    held.on(20, &thinking("Let me see how it folds."));
    held.on(400, &text_delta("It folds the events.\n"));
    held.on(900, &request_end(1, 900, 40, 0, 15));
    done_turn(&mut held, 1_000);

    let trace = held.trace(5_000);
    let lanes = Lanes::of(&trace.turns[0]);
    assert_eq!(lanes.span_ms, 1_000, "the turn's own clock");
    assert_eq!(of(&lanes, Track::You), [(0, 0, BarTone::Mark)]);
    assert_eq!(
        of(&lanes, Track::Model),
        [(10, 390, BarTone::Thinking), (400, 500, BarTone::Writing)]
    );
    assert!(of(&lanes, Track::Tools).is_empty());
    let tracks: Vec<Track> = lanes.bars.iter().map(|bar| bar.track).collect();
    let mut sorted = tracks.clone();
    sorted.sort();
    assert_eq!(tracks, sorted, "lane by lane");
}

/// A request that wrote no text thinks until its last thought ended and
/// writes after (here a reply of whitespace, which is no text: the thought
/// ended where it began); one that neither thought nor wrote is one bar,
/// writing; a reply that wrote at once has no thinking bar.
#[test]
fn a_request_with_no_text_splits_where_its_thought_ended() {
    let mut held = Held::new();
    held.begin(0, "read it");
    held.on(10, &request_start(1));
    held.on(30, &thinking("The file first."));
    held.on(300, &text_delta("\n\n"));
    held.on(500, &request_end(1, 900, 40, 0, 15));
    held.on(600, &start_read("c1", "src/lib.rs"));
    held.on(700, &end_ok("c1"));
    held.on(710, &request_start(2));
    held.on(900, &request_end(2, 900, 40, 0, 15));
    held.on(910, &request_start(3));
    held.on(910, &text_delta("At once.\n"));
    held.on(1_000, &request_end(3, 900, 40, 0, 15));
    done_turn(&mut held, 1_100);

    let trace = held.trace(1_100);
    let turn = &trace.turns[0];
    assert!(
        !turn
            .nodes
            .iter()
            .any(|node| matches!(node.kind, NodeKind::Text { .. }) && node.request == Some(1)),
        "whitespace is no text"
    );
    let lanes = Lanes::of(turn);
    assert_eq!(
        of(&lanes, Track::Model),
        [
            (10, 290, BarTone::Thinking),
            (300, 200, BarTone::Writing),
            (710, 190, BarTone::Writing),
            (910, 90, BarTone::Writing),
        ]
    );
    assert_eq!(of(&lanes, Track::Tools), [(600, 100, BarTone::Call)]);
}

/// A request that wrote, thought again and wrote again is split at its
/// first text: one thinking bar, then one writing bar to its end.
#[test]
fn a_request_with_several_texts_splits_at_the_first() {
    let mut held = Held::new();
    held.begin(0, "explain");
    held.on(10, &request_start(1));
    held.on(20, &thinking("First."));
    held.on(200, &text_delta("One part.\n"));
    held.on(400, &thinking("Then."));
    held.on(600, &text_delta("Another part.\n"));
    held.on(900, &request_end(1, 900, 40, 0, 15));
    done_turn(&mut held, 1_000);

    let trace = held.trace(1_000);
    let lanes = Lanes::of(&trace.turns[0]);
    assert_eq!(
        of(&lanes, Track::Model),
        [(10, 190, BarTone::Thinking), (200, 700, BarTone::Writing)]
    );
}

/// A reply continued past the length limit writes from the start of the
/// request that carries it on: that request is one writing bar.
#[test]
fn a_continued_reply_writes_from_the_start_of_the_next_request() {
    let mut held = Held::new();
    held.begin(0, "write it all");
    held.on(10, &request_start(1));
    held.on(100, &text_delta("The first half"));
    held.on(500, &request_end(1, 900, 2_000, 0, 50));
    held.on(510, &request_start(2));
    held.on(600, &text_delta(" and the rest."));
    held.on(900, &request_end(2, 950, 10, 0, 50));
    done_turn(&mut held, 1_000);

    let trace = held.trace(1_000);
    let lanes = Lanes::of(&trace.turns[0]);
    assert_eq!(
        of(&lanes, Track::Model),
        [
            (10, 90, BarTone::Thinking),
            (100, 400, BarTone::Writing),
            (510, 390, BarTone::Writing),
        ]
    );
}

/// A live turn whose clock has not moved: every bar at the start, none
/// across the lane (that is a saved turn's answer alone).
#[test]
fn a_live_turn_at_its_start_has_its_bars_at_the_start() {
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(0, &request_start(1));
    let trace = held.trace(0);
    let lanes = Lanes::of(&trace.turns[0]);
    assert_eq!(lanes.span_ms, 0);
    assert!(!lanes.saved);
    assert_eq!(
        of(&lanes, Track::Model),
        [(0, 0, BarTone::Writing)],
        "{lanes:?}"
    );
    for bar in &lanes.bars {
        assert_eq!(lanes.share(bar), (0., 0.), "{bar:?}");
    }
}

/// A call that runs is a running bar to now; one that failed, one denied and
/// one stopped say so; a wait on you is a bar of its own, and the call it
/// held ran from the answer.
#[test]
fn calls_and_waits_are_bars_in_the_tone_of_how_they_ended() {
    let mut held = Held::new();
    held.begin(0, "run it");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    held.on(1_000, &start_bash("c1"));
    held.on(1_010, &ask_bash("c1"));
    // Waiting: the call has no bar yet, the wait has.
    let lanes = Lanes::of(&held.trace(2_000).turns[0]);
    assert!(of(&lanes, Track::Tools).is_empty(), "{lanes:?}");
    assert_eq!(of(&lanes, Track::Waiting), [(1_010, 990, BarTone::Wait)]);

    let at = held.at(4_010);
    held.transcript
        .answered_at("c1", crate::ApprovalAnswer::AllowOnce, at);
    let lanes = Lanes::of(&held.trace(4_200).turns[0]);
    assert_eq!(of(&lanes, Track::Tools), [(4_010, 190, BarTone::Running)]);
    assert_eq!(of(&lanes, Track::Waiting), [(1_010, 3_000, BarTone::Wait)]);
    assert_eq!(lanes.span_ms, 4_200, "a running turn's clock is now");

    held.on(
        4_500,
        &AgentEvent::ToolEnd {
            call_id: "c1".to_string(),
            result: r#"{"code":"error","error":"exit 1"}"#.to_string(),
            held: None,
        },
    );
    held.on(4_600, &start_read("c2", "src/lib.rs"));
    held.on(4_900, &stopped());
    let lanes = Lanes::of(&held.trace(5_000).turns[0]);
    assert_eq!(
        of(&lanes, Track::Tools),
        [
            (4_010, 490, BarTone::Failed),
            (4_600, 300, BarTone::Stopped)
        ]
    );
}

/// A saved turn has no clock: its mark stands at the start and its answer
/// takes the whole lane.
#[test]
fn a_saved_turn_is_a_mark_and_one_bar() {
    let mut held = Held::new();
    held.transcript
        .replay_saved("what is this?".to_string(), "A reducer.".to_string());
    let trace = held.trace(0);
    let lanes = Lanes::of(&trace.turns[0]);
    assert_eq!(lanes.span_ms, 0);
    assert!(lanes.saved);
    let tracks: Vec<(Track, BarTone)> =
        lanes.bars.iter().map(|bar| (bar.track, bar.tone)).collect();
    assert_eq!(
        tracks,
        [
            (Track::You, BarTone::Mark),
            (Track::Model, BarTone::Writing)
        ]
    );
    assert_eq!(lanes.share(&lanes.bars[0]), (0., 0.));
    assert_eq!(lanes.share(&lanes.bars[1]), (0., 1.));
}

/// A bar's place along its lane is its share of the turn's clock, never
/// past either end.
#[test]
fn a_bar_lies_at_its_share_of_the_clock() {
    let turn = TraceTurn {
        n: 1,
        began: std::time::SystemTime::UNIX_EPOCH,
        elapsed_ms: 2_000,
        tokens_in: 0,
        tokens_out: 0,
        unreported: 0,
        outcome: crate::turn::trace::TurnStatus::Done,
        saved: false,
        nodes: Vec::new(),
        edges: Vec::new(),
    };
    let lanes = Lanes {
        span_ms: turn.elapsed_ms,
        bars: Vec::new(),
        saved: false,
    };
    let bar = |began_ms, took_ms| Bar {
        track: Track::Tools,
        node: crate::turn::trace::NodeId(1),
        began_ms,
        took_ms,
        tone: BarTone::Call,
    };
    assert_eq!(lanes.share(&bar(500, 500)), (0.25, 0.5));
    assert_eq!(lanes.share(&bar(1_500, 5_000)), (0.75, 1.));
    assert_eq!(Lanes::of(&turn).bars, [], "no nodes, no bars");
    assert_eq!(
        Track::ALL.map(Track::words),
        ["You", "Model", "Tools", "Waiting"]
    );
}
