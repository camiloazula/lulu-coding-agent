//! The trace plane's geometry tests: the spine, fans, folds, waits, frames and edges.
use super::viewport::KEEP;
use super::*;

use agent::turn::trace::{
    ContextAside, EdgeKind, Lane, NodeCell, NodeId, NodeKind, NodeStatus, Trace, TraceEdge,
    TraceNode, TraceTurn, TurnStatus,
};

mod digests;
mod walking;
mod zoom;

fn default_metrics() -> TraceMetrics {
    TraceMetrics::at(Zoom::Near, TextSize::DEFAULT)
}

fn node(id: u64, kind: NodeKind, row: usize, lane: Lane) -> TraceNode {
    TraceNode {
        id: NodeId(id),
        kind,
        label: format!("node {id}"),
        began_ms: 0,
        elapsed_ms: 0,
        status: NodeStatus::Done,
        request: None,
        cell: NodeCell { row, lane },
        inside: None,
        step: None,
    }
}

fn turn(nodes: Vec<TraceNode>, edges: &[(u64, u64)]) -> TraceTurn {
    TraceTurn {
        n: 1,
        began: std::time::SystemTime::UNIX_EPOCH,
        elapsed_ms: 0,
        tokens_in: 0,
        tokens_out: 0,
        unreported: 0,
        outcome: TurnStatus::Done,
        saved: false,
        nodes,
        edges: edges
            .iter()
            .map(|(from, to)| TraceEdge {
                from: NodeId(*from),
                to: NodeId(*to),
                kind: EdgeKind::Next,
            })
            .collect(),
    }
}

fn of(turns: Vec<TraceTurn>) -> Trace {
    Trace { turns }
}

fn at(plane: &Plane, id: u64) -> Rect {
    plane.node(NodeId(id)).expect("drawn").rect
}

/// Sizes follow the text size: a card at the default is 220 px wide,
/// and every size grows, never shrinks, as the text does.
#[test]
fn the_cards_follow_the_text_size() {
    let small = TraceMetrics::at(Zoom::Near, TextSize::MIN);
    let default = default_metrics();
    let large = TraceMetrics::at(Zoom::Near, TextSize::MAX);
    assert_eq!(default.node_w, 222.);
    for (smaller, larger) in [(small, default), (default, large)] {
        assert!(
            smaller.node_w <= larger.node_w
                && smaller.node_h <= larger.node_h
                && smaller.tile <= larger.tile
        );
        assert!(smaller.chip_h <= larger.chip_h && smaller.aside_w <= larger.aside_w);
    }
    assert!(large.node_w > default.node_w && large.node_h > default.node_h);
    // The two rows fit the card at every size.
    for size in [TextSize::MIN, TextSize::DEFAULT, TextSize::MAX] {
        let at = TraceMetrics::at(Zoom::Near, size);
        assert!(
            at.pad_y * 2. + at.tile + at.line_gap + TextRole::Ui.line_at(size) <= at.node_h + 0.01
        );
    }
}

/// The spine: your message, a request and the end one under another in
/// the middle column, joined at their ports.
#[test]
fn the_spine_runs_down_the_middle() {
    let trace = of(vec![turn(
        vec![
            node(1, NodeKind::You, 0, Lane::Spine),
            node(2, NodeKind::Thinking, 1, Lane::Spine),
            node(3, NodeKind::End(TurnStatus::Done), 2, Lane::Spine),
        ],
        &[(1, 2), (2, 3)],
    )]);
    let metrics = default_metrics();
    let plane = lay_out(&trace, &metrics);
    let (you, model, end) = (at(&plane, 1), at(&plane, 2), at(&plane, 3));
    for card in [you, model, end] {
        assert!((card.centre_x()).abs() < 1., "on the spine: {card:?}");
        assert_eq!((card.width, card.height), (metrics.node_w, metrics.node_h));
    }
    assert_eq!(
        model.y - you.bottom(),
        metrics.frame.row_gap,
        "a row's room for the edge"
    );
    assert_eq!(end.y - model.bottom(), metrics.frame.row_gap);
    assert_eq!(plane.edges.len(), 2);
    assert_eq!(plane.edges[0].start, you.out_port());
    assert_eq!(plane.edges[0].end, model.in_port());
    let ports = |id| {
        let found = plane.node(NodeId(id)).unwrap();
        (found.has_in, found.has_out)
    };
    assert_eq!(ports(1), (false, true), "your message has no way in");
    assert_eq!(ports(2), (true, true));
    assert_eq!(ports(3), (true, false), "the end, no way out");
    let frame = plane.frames[0].rect;
    assert_eq!(frame.y, 0.);
    assert_eq!(you.y, metrics.frame.top);
    assert_eq!(frame.bottom(), end.bottom() + metrics.frame.pad);
    assert!((frame.centre_x()).abs() < 1., "centred on the spine");
}

/// A fan's calls stand side by side, centred on the spine, a card and a
/// gap apart; the frame is wide enough for them.
#[test]
fn a_fan_is_centred_on_the_spine() {
    let fan = |id, at| node(id, NodeKind::Thinking, 1, Lane::Fan { at, of: 3 });
    let trace = of(vec![turn(
        vec![
            node(1, NodeKind::You, 0, Lane::Spine),
            fan(2, 0),
            fan(3, 1),
            fan(4, 2),
        ],
        &[(1, 2), (1, 3), (1, 4)],
    )]);
    let metrics = default_metrics();
    let plane = lay_out(&trace, &metrics);
    let (left, middle, right) = (at(&plane, 2), at(&plane, 3), at(&plane, 4));
    assert!(middle.centre_x().abs() < 1.);
    assert_eq!(left.y, middle.y);
    assert_eq!(right.y, middle.y);
    assert!((middle.x - left.right() - metrics.frame.col_gap).abs() < 1.);
    assert!((left.centre_x() + right.centre_x()).abs() < 1., "symmetric");
    let frame = plane.frames[0].rect;
    assert!(
        frame.x <= left.x - metrics.frame.pad + 1.
            && frame.right() >= right.right() + metrics.frame.pad - 1.
    );
    // Each call's edge leaves the one port and comes in at its own.
    let ends: Vec<Pt> = plane.edges.iter().map(|edge| edge.end).collect();
    assert_eq!(ends, [left.in_port(), middle.in_port(), right.in_port()]);
}

/// A fold is one card on the spine; the calls inside it are not drawn,
/// and a wait on one of them sits on the edge into the fold.
#[test]
fn a_fold_is_one_card_and_its_calls_are_inside_it() {
    let mut calls: Vec<TraceNode> = (0..6)
        .map(|at| {
            let mut call = node(
                10 + at,
                NodeKind::Thinking,
                1,
                Lane::Fan {
                    at: at as usize,
                    of: 6,
                },
            );
            call.inside = Some(NodeId(9));
            call
        })
        .collect();
    let mut wait = node(
        20,
        NodeKind::Waiting {
            held: NodeId(12),
            asked: agent::turn::trace::Asked::default(),
        },
        1,
        Lane::OnEdge,
    );
    wait.inside = Some(NodeId(9));
    let mut nodes = vec![
        node(1, NodeKind::You, 0, Lane::Spine),
        node(
            9,
            NodeKind::Fold {
                calls: (10..16).map(NodeId).collect(),
            },
            1,
            Lane::Spine,
        ),
    ];
    nodes.append(&mut calls);
    nodes.push(wait);
    let trace = of(vec![turn(nodes, &[(1, 9)])]);
    let plane = lay_out(&trace, &default_metrics());
    assert_eq!(plane.nodes.len(), 2, "your message and the fold");
    assert!(at(&plane, 9).centre_x().abs() < 1.);
    assert_eq!(plane.waits.len(), 1);
    let mid = midpoint(at(&plane, 1).out_port(), at(&plane, 9).in_port());
    assert_eq!(
        plane.waits[0].centre,
        Pt {
            x: mid.x.round(),
            y: mid.y.round()
        },
        "on the edge into the fold"
    );
}

/// Six gated calls folded into one card, each waited on: one chip on the
/// edge into the fold says them all, and the frame and the plane hold it.
#[test]
fn the_waits_on_one_edge_are_one_chip() {
    let mut nodes = vec![
        node(1, NodeKind::You, 0, Lane::Spine),
        node(
            9,
            NodeKind::Fold {
                calls: (10..16).map(NodeId).collect(),
            },
            1,
            Lane::Spine,
        ),
    ];
    for at in 0..6_u64 {
        let mut call = node(
            10 + at,
            NodeKind::Thinking,
            1,
            Lane::Fan {
                at: at as usize,
                of: 6,
            },
        );
        call.inside = Some(NodeId(9));
        nodes.push(call);
        let mut wait = node(
            20 + at,
            NodeKind::Waiting {
                held: NodeId(10 + at),
                asked: agent::turn::trace::Asked::default(),
            },
            1,
            Lane::OnEdge,
        );
        wait.inside = Some(NodeId(9));
        nodes.push(wait);
    }
    let trace = of(vec![turn(nodes, &[(1, 9)])]);
    let metrics = default_metrics();
    let plane = lay_out(&trace, &metrics);
    assert_eq!(plane.waits.len(), 1, "one chip: {:?}", plane.waits);
    let chip = &plane.waits[0];
    assert_eq!(chip.ids, (20..26).map(NodeId).collect::<Vec<_>>());
    let frame = plane.frames[0].rect;
    assert!(frame.x <= chip.rect.x && frame.right() >= chip.rect.right());
    assert!(plane.bounds.right() >= chip.rect.right());
    assert_eq!(
        plane.rect_of(NodeId(23)),
        Some(chip.rect),
        "a wait in it is drawn"
    );
}

/// A wait sits at the middle of the edge into the call it held.
#[test]
fn a_wait_sits_on_the_edge_into_its_call() {
    let fan = |id, at| node(id, NodeKind::Thinking, 1, Lane::Fan { at, of: 2 });
    let trace = of(vec![turn(
        vec![
            node(1, NodeKind::You, 0, Lane::Spine),
            fan(2, 0),
            fan(3, 1),
            node(
                4,
                NodeKind::Waiting {
                    held: NodeId(3),
                    asked: agent::turn::trace::Asked::default(),
                },
                1,
                Lane::OnEdge,
            ),
        ],
        &[(1, 2), (1, 3)],
    )]);
    let metrics = default_metrics();
    let plane = lay_out(&trace, &metrics);
    let (you, held) = (at(&plane, 1), at(&plane, 3));
    let wait = &plane.waits[0];
    assert_eq!(wait.ids, [NodeId(4)]);
    let mid = midpoint(you.out_port(), held.in_port());
    assert_eq!(
        wait.centre,
        Pt {
            x: mid.x.round(),
            y: mid.y.round()
        }
    );
    assert!(
        wait.centre.y > you.bottom() && wait.centre.y < held.y,
        "between the rows"
    );
    assert!(wait.centre.x > 0., "on the way to the right-hand call");
    assert!(plane.node(NodeId(4)).is_none(), "a wait is no card");
}

/// Frames stack down the plane, a gap apart, and a saved turn has the
/// quiet row over the first of them.
#[test]
fn frames_stack_down_the_plane_with_the_saved_row_over_the_first_saved() {
    let saved = |n: u64| {
        let mut kept = turn(
            vec![
                node(n * 10, NodeKind::You, 0, Lane::Spine),
                node(n * 10 + 1, NodeKind::Text { answer: true }, 1, Lane::Spine),
            ],
            &[(n * 10, n * 10 + 1)],
        );
        kept.saved = true;
        kept
    };
    let live = turn(vec![node(99, NodeKind::You, 0, Lane::Spine)], &[]);
    let trace = of(vec![saved(1), saved(2), live]);
    let metrics = default_metrics();
    let plane = lay_out(&trace, &metrics);
    assert_eq!(plane.notices.len(), 1, "one row over a run of saved turns");
    let notice = plane.notices[0];
    let frames: Vec<Rect> = plane.frames.iter().map(|frame| frame.rect).collect();
    assert_eq!(frames.len(), 3);
    assert!(notice.bottom() <= frames[0].y, "over the first saved turn");
    for pair in frames.windows(2) {
        assert_eq!(pair[1].y - pair[0].bottom(), metrics.frame.gap);
    }
    assert_eq!(plane.bounds.y, notice.y);
    assert_eq!(plane.bounds.bottom(), frames[2].bottom());
    // A turn of one card is one row tall.
    assert_eq!(
        frames[2].height,
        metrics.frame.top + metrics.node_h + metrics.frame.pad
    );
    assert!(lay_out(&of(vec![turn(vec![], &[])]), &metrics)
        .notices
        .is_empty());
    // A saved turn after a recorded one opens a run of its own.
    let live = turn(vec![node(98, NodeKind::You, 0, Lane::Spine)], &[]);
    let again = lay_out(&of(vec![saved(1), live, saved(3)]), &metrics);
    assert_eq!(again.notices.len(), 2);
}

/// A hook stands aside its row, right of the row's cards, inside the
/// frame.
#[test]
fn an_aside_stands_right_of_its_row() {
    let trace = of(vec![turn(
        vec![
            node(1, NodeKind::You, 0, Lane::Spine),
            node(2, NodeKind::Hook, 0, Lane::Aside { at: 0 }),
            node(
                3,
                NodeKind::Context(ContextAside::Cut),
                0,
                Lane::Aside { at: 1 },
            ),
        ],
        &[],
    )]);
    let metrics = default_metrics();
    let plane = lay_out(&trace, &metrics);
    let you = at(&plane, 1);
    let (hook, cut) = (plane.asides[0].rect, plane.asides[1].rect);
    assert!((hook.x - you.right() - metrics.frame.col_gap).abs() < 1.);
    assert!(cut.x > hook.right());
    assert!(
        hook.y > you.y && hook.bottom() < you.bottom(),
        "in the row's middle"
    );
    assert!(plane.frames[0].rect.right() >= cut.right() + metrics.frame.pad - 1.);
}

/// The edge into a node that runs is the live one.
#[test]
fn the_edge_into_a_running_node_is_live() {
    let mut running = node(2, NodeKind::Thinking, 1, Lane::Spine);
    running.status = NodeStatus::Running;
    let trace = of(vec![turn(
        vec![node(1, NodeKind::You, 0, Lane::Spine), running],
        &[(1, 2)],
    )]);
    let plane = lay_out(&trace, &default_metrics());
    assert!(plane.edges[0].live);
}

/// A pan keeps some of the plane in view: dragged far off any way, the
/// session stays on screen, and a pan inside the room is kept.
#[test]
fn a_pan_never_loses_the_session() {
    let bounds = Rect {
        x: -150.,
        y: 0.,
        width: 300.,
        height: 2_000.,
    };
    let view = Viewport {
        width: 800.,
        height: 600.,
    };
    let kept = clamp(Pan { x: 20., y: -400. }, bounds, view);
    assert_eq!(kept, Pan { x: 20., y: -400. });
    let up = clamp(Pan { x: 0., y: -10_000. }, bounds, view);
    assert_eq!(up.y, KEEP - bounds.bottom(), "the foot stays in view");
    let down = clamp(Pan { x: 0., y: 10_000. }, bounds, view);
    assert_eq!(
        down.y,
        view.height - KEEP - bounds.y,
        "the top stays in view"
    );
    let left = clamp(Pan { x: -10_000., y: 0. }, bounds, view);
    assert_eq!(left.x, -view.width / 2. + KEEP - bounds.right());
    let right = clamp(Pan { x: 10_000., y: 0. }, bounds, view);
    assert_eq!(right.x, view.width / 2. - KEEP - bounds.x);
    // On a tiny view the room shrinks with it and still holds.
    let tiny = clamp(
        Pan { x: 0., y: 10_000. },
        bounds,
        Viewport {
            width: 100.,
            height: 100.,
        },
    );
    assert_eq!(tiny.y, 75.);
}

/// The plane opens on the last turn's top (on the whole session when it
/// fits); following moves it only when the newest is out of view, and
/// then just so far that it is in view. While it follows a turn
/// taller than the view it keeps the turn's foot in view.
#[test]
fn the_plane_opens_on_the_last_turn_and_follows_its_foot() {
    let long = |n: u64, rows: usize| {
        turn(
            (0..rows)
                .map(|row| node(n * 100 + row as u64, NodeKind::Thinking, row, Lane::Spine))
                .collect(),
            &[],
        )
    };
    let metrics = default_metrics();
    let plane = lay_out(&of(vec![long(1, 2), long(2, 3)]), &metrics);
    let last = plane.frames[1].rect;
    let short = Viewport {
        width: 800.,
        height: 300.,
    };
    let open = opening(&plane, &metrics, short);
    assert_eq!(open.x, 0.);
    assert_eq!(
        last.y + open.y,
        Safe::of(&metrics, false).top,
        "its top in view, under the controls"
    );
    let tall = Viewport {
        width: 800.,
        height: 2_000.,
    };
    assert_eq!(
        opening(&plane, &metrics, tall).y,
        Safe::of(&metrics, false).top,
        "it all fits: the session from its top"
    );
    // Everything in view: following moves nothing.
    let fits = opening(&plane, &metrics, tall);
    assert_eq!(follow(fits, &plane, &metrics, tall), fits, "it stays put");
    // The foot below the view: it comes up just far enough.
    let moved = follow(open, &plane, &metrics, short);
    assert_eq!(moved.x, open.x);
    assert_eq!(
        last.bottom() + moved.y,
        short.height - metrics.frame.pad,
        "its foot at the view's foot"
    );
    assert_eq!(
        follow(moved, &plane, &metrics, short),
        moved,
        "and stays there"
    );
    // A turn only a little too tall for the view under the controls:
    // following shows its newest card whole and keeps its top (its
    // title) clear of the controls; the frame's own room at its foot
    // goes past the view's foot.
    let snug = Viewport {
        width: 800.,
        height: Safe::of(&metrics, false).top + last.height,
    };
    let open = Pan {
        x: 0.,
        y: Safe::of(&metrics, false).top - last.y + 40.,
    };
    let kept = follow(open, &plane, &metrics, snug);
    assert_eq!(
        last.y + kept.y,
        Safe::of(&metrics, false).top,
        "its top in view"
    );
    assert!(
        last.bottom() - metrics.frame.pad + kept.y <= snug.height,
        "its newest card whole"
    );
}

/// A dash pattern moved along: the dashes are `on` long, `off` apart,
/// and moving the pattern moves where the first one starts.
#[test]
fn dashes_are_on_and_off_and_move_with_the_offset() {
    let line = [Pt { x: 0., y: 0. }, Pt { x: 0., y: 20. }];
    let still = dashes(&line, 4., 4., 0.);
    assert_eq!(still.len(), 3, "{still:?}");
    assert_eq!(still[0].first().unwrap().y, 0.);
    assert!((still[0].last().unwrap().y - 4.).abs() < 0.01);
    assert!((still[1].first().unwrap().y - 8.).abs() < 0.01);
    let moved = dashes(&line, 4., 4., 2.);
    assert!((moved[0].first().unwrap().y - 2.).abs() < 0.01, "moved on");
    assert!((moved[1].first().unwrap().y - 10.).abs() < 0.01);
    let further = dashes(&line, 4., 4., 6.);
    assert!((further[0].first().unwrap().y - 0.).abs() < 0.01);
    assert!(
        (further[0].last().unwrap().y - 2.).abs() < 0.01,
        "the tail of a dash that began before the line"
    );
    // A whole period on is the same as none.
    assert_eq!(dashes(&line, 4., 4., 8.), still);
    assert!(dashes(&line[..1], 4., 4., 0.).is_empty());
}

/// An edge leaves and arrives upright, and runs through its middle.
#[test]
fn an_edge_is_upright_at_both_ends() {
    let (start, end) = (Pt { x: 0., y: 0. }, Pt { x: 200., y: 100. });
    let points = along(start, end, 16);
    assert_eq!(points.first(), Some(&start));
    assert_eq!(points.last(), Some(&end));
    let (first, last) = (points[1], points[15]);
    assert!(
        first.x - start.x < (first.y - start.y) / 3.,
        "it leaves straight down: {first:?}"
    );
    assert!(
        end.x - last.x < (end.y - last.y) / 3.,
        "it arrives straight down: {last:?}"
    );
    let middle = points[8];
    let mid = midpoint(start, end);
    assert!((middle.x - mid.x).abs() < 0.01 && (middle.y - mid.y).abs() < 0.01);
}
