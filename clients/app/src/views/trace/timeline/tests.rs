//! The timeline's tests: each turn's share of the time, the track, spans and the window.
use super::*;
use crate::views::trace::geometry::{self, Pan, TraceMetrics, Zoom};
use agent::turn::trace::BarTone;

/// Each turn is its share of the time lulu worked, a short one no
/// narrower than the least and a saved one narrow, the gap between
/// them; the whole is the track's width.
#[test]
fn a_turn_is_its_share_of_the_time_with_floors() {
    let laid = blocks(
        &[(0, true), (2_700, false), (48_000, false), (15_000, false)],
        400.,
    );
    assert_eq!(laid.len(), 4);
    assert_eq!(laid[0].width, SAVED_W, "saved: no clock");
    assert_eq!(laid[1].width, LEAST_W, "a short turn keeps the least");
    let ratio = laid[2].width / laid[3].width;
    assert!((ratio - 48. / 15.).abs() < 0.01, "{ratio}");
    for pair in laid.windows(2) {
        assert!((pair[1].x - (pair[0].x + pair[0].width) - GAP).abs() < 0.01);
    }
    let end = laid[3].x + laid[3].width;
    assert!((end - 400.).abs() < 0.5, "{end}");
}

/// A session too long for the sizes gets less of each and still fits.
#[test]
fn a_long_session_fits() {
    let turns: Vec<(u64, bool)> = (0..300).map(|at| (1_000 + at, at % 7 == 0)).collect();
    let laid = blocks(&turns, 500.);
    let last = laid.last().unwrap();
    assert!(last.x + last.width <= 500.5, "{}", last.x + last.width);
    assert!(laid.iter().all(|block| block.width > 0.));
    assert!(laid
        .windows(2)
        .all(|pair| pair[1].x >= pair[0].x + pair[0].width));
}

/// Down the plane and along the strip are read from each other on the
/// line through the points, held at the ends; a stretch of plane with no
/// time (a gap) keeps its place on the strip.
#[test]
fn the_map_reads_both_ways() {
    let map = Map {
        points: vec![(0., 0.), (100., 50.), (140., 50.), (240., 250.)],
    };
    assert_eq!(map.x_at(-10.), 0.);
    assert_eq!(map.x_at(50.), 25.);
    assert_eq!(map.x_at(120.), 50.);
    assert_eq!(map.x_at(190.), 150.);
    assert_eq!(map.x_at(999.), 250.);
    assert_eq!(map.y_at(25.), 50.);
    assert_eq!(map.y_at(150.), 190.);
    assert_eq!(map.y_at(50.), 100.);
    assert_eq!(Map::default().x_at(10.), 0.);
}

/// A place on the track is read as time and back: inside a block, that
/// far through its turn; in a gap, the end of the turn before; before
/// the first, its start; past the last, its end.
#[test]
fn a_place_on_the_track_is_a_moment() {
    let laid = [
        Block { x: 0., width: 100. },
        Block {
            x: 106.,
            width: 50.,
        },
    ];
    let at = |x| point_at(&laid, x).unwrap();
    assert_eq!(
        at(25.),
        Point {
            turn: 0,
            share: 0.25
        }
    );
    assert_eq!(at(103.), Point { turn: 0, share: 1. }, "the gap");
    assert_eq!(
        at(131.),
        Point {
            turn: 1,
            share: 0.5
        }
    );
    assert_eq!(at(-4.), Point { turn: 0, share: 0. });
    assert_eq!(at(400.), Point { turn: 1, share: 1. });
    assert_eq!(x_of(&laid, at(131.)), 131.);
    assert_eq!(point_at(&[], 10.), None);
}

fn bar(track: Track, node: u64, began_ms: u64, took_ms: u64) -> agent::turn::trace::Bar {
    agent::turn::trace::Bar {
        track,
        node: NodeId(node),
        began_ms,
        took_ms,
        tone: BarTone::Writing,
    }
}

/// A span's totals: the time it covers across turns, each lane's busy
/// time inside it, calls side by side counted once, a saved turn none.
#[test]
fn a_span_counts_its_time_and_each_lane_once() {
    let first = Rc::new(Lanes {
        span_ms: 10_000,
        bars: vec![
            bar(Track::Model, 1, 0, 4_000),
            // Two calls side by side: 5 s to 9 s, counted once.
            bar(Track::Tools, 2, 5_000, 3_000),
            bar(Track::Tools, 3, 6_000, 3_000),
        ],
        saved: false,
    });
    let saved = Rc::new(Lanes {
        span_ms: 0,
        bars: vec![bar(Track::Model, 4, 0, 0)],
        saved: true,
    });
    let last = Rc::new(Lanes {
        span_ms: 4_000,
        bars: vec![
            bar(Track::Waiting, 5, 0, 1_000),
            bar(Track::Model, 6, 1_000, 3_000),
        ],
        saved: false,
    });
    let lanes = [first, saved, last];
    // From 2 s into the first turn to halfway through the last.
    let got = totals(
        &lanes,
        Point {
            turn: 0,
            share: 0.2,
        },
        Point {
            turn: 2,
            share: 0.5,
        },
    );
    assert_eq!(got.ms, 8_000 + 2_000);
    assert_eq!(got.lanes, [2_000 + 1_000, 4_000, 1_000]);
    let duration = agent::present::duration;
    assert_eq!(
        summary(got),
        [
            duration(10_000),
            format!("Model {}", duration(3_000)),
            format!("Tools {}", duration(4_000)),
            format!("Waiting {}", duration(1_000)),
        ]
        .join(agent::present::FACT_SEPARATOR)
    );
    // A span over the saved turn alone has no clock.
    let none = totals(
        &lanes,
        Point { turn: 1, share: 0. },
        Point { turn: 1, share: 1. },
    );
    assert_eq!(summary(none), "No clock");
}

/// A node is in a span when one of its bars meets it; a node with no
/// bar, when its turn does.
#[test]
fn a_span_holds_the_nodes_that_ran_in_it() {
    let lanes = [Rc::new(Lanes {
        span_ms: 10_000,
        bars: vec![
            bar(Track::Model, 1, 0, 2_000),
            bar(Track::Tools, 2, 6_000, 1_000),
        ],
        saved: false,
    })];
    let range = Range {
        from: Point {
            turn: 0,
            share: 0.5,
        },
        to: Point {
            turn: 0,
            share: 0.8,
        },
        chosen: None,
    };
    assert!(range.holds(&lanes, 0, NodeId(2)), "the call ran in it");
    assert!(
        !range.holds(&lanes, 0, NodeId(1)),
        "the request ended before"
    );
    assert!(range.holds(&lanes, 0, NodeId(9)), "no bar: its turn");
    assert!(!range.holds(&lanes, 3, NodeId(9)), "another turn");
}

/// A pan read as a window and the window read back as a pan is the same
/// pan: dragging the window and panning the plane agree.
#[test]
fn the_window_and_the_pan_agree() {
    let metrics = TraceMetrics::at(Zoom::Near, crate::theme::TextSize::DEFAULT);
    let map = Map {
        points: vec![(0., 0.), (2_000., 400.)],
    };
    let view = geometry::Viewport {
        width: 800.,
        height: 600.,
    };
    let pan = Pan { x: 0., y: -500. };
    let window = window(&map, pan, view, &metrics, 400.);
    let back = pan_for(&map, window.x, pan, &metrics);
    assert!((back.y - pan.y).abs() < 1., "{back:?}");
    assert!(window.width > WINDOW_LEAST);
}
