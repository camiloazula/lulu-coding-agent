//! The plane at each zoom: its steps, far and mid turns, what is in view, fit and follow.

use super::*;

/// A turn of `rows` spine nodes, ids from `n * 100`, each joined to the
/// next.
fn column(n: u64, rows: usize) -> TraceTurn {
    let nodes = (0..rows)
        .map(|row| node(n * 100 + row as u64, NodeKind::Thinking, row, Lane::Spine))
        .collect();
    let edges: Vec<(u64, u64)> = (1..rows)
        .map(|row| (n * 100 + row as u64 - 1, n * 100 + row as u64))
        .collect();
    turn(nodes, &edges)
}

/// Every step's sizes follow the text size, at its smallest and its
/// largest: a chip at Mid is a control high (28 px at the default) and
/// smaller than a card, its rows closer; a block at Far is wider than a
/// card and holds its four lanes.
#[test]
fn each_step_follows_the_text_size() {
    let default = TraceMetrics::at(Zoom::Mid, TextSize::DEFAULT);
    assert_eq!(default.node_h, 28.);
    for size in [TextSize::MIN, TextSize::DEFAULT, TextSize::MAX] {
        let (near, mid, far) = (
            TraceMetrics::at(Zoom::Near, size),
            TraceMetrics::at(Zoom::Mid, size),
            TraceMetrics::at(Zoom::Far, size),
        );
        assert_eq!(
            (near.zoom, mid.zoom, far.zoom),
            (Zoom::Near, Zoom::Mid, Zoom::Far)
        );
        assert_eq!(mid.node_h, space::control(size), "{size:?}");
        assert!(mid.node_w < near.node_w && mid.node_h < near.node_h);
        assert!(mid.frame.row_gap < near.frame.row_gap);
        assert!(mid.tile + 2. * mid.pad_y <= mid.node_h);
        assert!(mid.wait_w <= mid.chip_h + 0.01, "a wait is its glyph");
        assert!(far.far.width > near.node_w);
        assert!(far.frame.top + 4. * far.far.lane_h + 3. * far.far.lane_gap < far.far.height);
    }
    let (small, large) = (
        TraceMetrics::at(Zoom::Far, TextSize::MIN),
        TraceMetrics::at(Zoom::Far, TextSize::MAX),
    );
    assert!(small.far.width < large.far.width && small.far.height < large.far.height);
    assert!(small.chrome.rail_w < large.chrome.rail_w);
    let (small, large) = (
        TraceMetrics::at(Zoom::Mid, TextSize::MIN),
        TraceMetrics::at(Zoom::Mid, TextSize::MAX),
    );
    assert!(small.node_w < large.node_w && small.node_h < large.node_h);
}

/// At Mid a turn is much shorter than at Near; at Far every turn is the
/// same block and holds no node, edge or small node.
#[test]
fn a_turn_at_far_is_one_block_and_at_mid_a_short_one() {
    let trace = of(vec![column(1, 12), column(2, 3)]);
    let size = TextSize::DEFAULT;
    let near = lay_out(&trace, &TraceMetrics::at(Zoom::Near, size));
    let mid = lay_out(&trace, &TraceMetrics::at(Zoom::Mid, size));
    let far_m = TraceMetrics::at(Zoom::Far, size);
    let far = lay_out(&trace, &far_m);
    assert!(mid.frames[0].rect.height < near.frames[0].rect.height / 2.);
    assert_eq!(mid.nodes.len(), near.nodes.len(), "every node a chip");
    assert!(far.nodes.is_empty() && far.edges.is_empty() && far.waits.is_empty());
    for frame in &far.frames {
        assert_eq!(
            (frame.rect.width, frame.rect.height),
            (far_m.far.width, far_m.far.height)
        );
    }
    assert_eq!(
        far.frames[1].rect.y - far.frames[0].rect.bottom(),
        far_m.frame.gap
    );
}

/// Only what meets the view is shown: the frames there, and in them the
/// cards and edges there; a view off the plane shows nothing, and the
/// lists say each one by its place in the plane's.
#[test]
fn only_what_meets_the_view_is_shown() {
    let trace = of((1..=10).map(|n| column(n, 6)).collect());
    let metrics = default_metrics();
    let plane = lay_out(&trace, &metrics);
    let view = Viewport {
        width: 800.,
        height: 600.,
    };
    let third = plane.frames[3].rect;
    let pan = Pan {
        x: 0.,
        y: -(third.y + metrics.frame.top),
    };
    let shown = plane.shown(visible(pan, view), 0.);
    assert!(shown.frames.contains(&3), "{shown:?}");
    assert!(shown.frames.len() <= 2, "the frames there: {shown:?}");
    let seen = visible(pan, view);
    for at in &shown.nodes {
        assert!(plane.nodes[*at].rect.meets(&seen));
    }
    let missed = (0..plane.nodes.len())
        .filter(|at| !shown.nodes.contains(at))
        .filter(|at| plane.nodes[*at].rect.meets(&seen))
        .count();
    assert_eq!(missed, 0, "everything there is shown");
    assert!(shown.nodes.len() < plane.nodes.len() / 4);
    for at in &shown.edges {
        let edge = &plane.edges[*at];
        assert!(Rect::spanning(edge.start, edge.end).meets(&seen));
    }
    assert!(!shown.edges.is_empty());
    // A margin builds a little past the view.
    let more = plane.shown(visible(pan, view), 200.);
    assert!(more.nodes.len() > shown.nodes.len());
    // Off the plane: nothing.
    let away = plane.shown(visible(Pan { x: 0., y: 100_000. }, view), 0.);
    assert_eq!(away, VisibleNodes::default());
    let wide = plane.shown(visible(Pan { x: 5_000., y: 0. }, view), 0.);
    assert!(wide.frames.is_empty() && wide.nodes.is_empty());
}

/// The frame at a place down the plane: the one there, or in a gap the
/// nearer of the two; over the first, the first; under the last, the
/// last.
#[test]
fn the_frame_at_a_place_is_the_nearest() {
    let metrics = default_metrics();
    let plane = lay_out(&of(vec![column(1, 2), column(2, 2)]), &metrics);
    let (first, second) = (plane.frames[0].rect, plane.frames[1].rect);
    assert_eq!(plane.frame_at(first.y + 10.), Some(0));
    assert_eq!(plane.frame_at(first.bottom() + 2.), Some(0));
    assert_eq!(plane.frame_at(second.y - 2.), Some(1));
    assert_eq!(plane.frame_at(-500.), Some(0));
    assert_eq!(plane.frame_at(second.bottom() + 500.), Some(1));
    assert_eq!(Plane::default().frame_at(0.), None);
}

/// A step of zoom keeps the reader's place: the turn at the view's
/// middle stays there, at the same share of its height, at every step;
/// and about a point (a pinch's), that point's turn stays under it.
#[test]
fn a_step_of_zoom_keeps_the_turn_at_the_middle() {
    let trace = of((1..=6).map(|n| column(n, 5)).collect());
    let size = TextSize::DEFAULT;
    let view = Viewport {
        width: 1_000.,
        height: 700.,
    };
    let near = lay_out(&trace, &TraceMetrics::at(Zoom::Near, size));
    let third = near.frames[2].rect;
    // The view's middle 40 % of the way down the third turn.
    let pan = Pan {
        x: 30.,
        y: view.height / 2. - (third.y + 0.4 * third.height),
    };
    let anchor = anchor_at(&near, pan, view.height / 2.).unwrap();
    assert_eq!(anchor.turn, 2);
    assert!((anchor.share - 0.4).abs() < 0.01);
    for zoom in [Zoom::Mid, Zoom::Far] {
        let other = lay_out(&trace, &TraceMetrics::at(zoom, size));
        let kept = anchored(&other, anchor).unwrap();
        let frame = other.frames[2].rect;
        let at = frame.y + 0.4 * frame.height + kept.y;
        assert!((at - view.height / 2.).abs() <= 1., "{zoom:?}: {at}");
        assert_eq!(kept.x, 0., "the spine in the middle");
        assert_eq!(anchor_at(&other, kept, view.height / 2.).unwrap().turn, 2);
    }
    // About a point near the top: that point's turn stays under it.
    let at_y = 80.;
    let anchor = anchor_at(&near, pan, at_y).unwrap();
    let mid = lay_out(&trace, &TraceMetrics::at(Zoom::Mid, size));
    let kept = anchored(&mid, anchor).unwrap();
    assert_eq!(anchor_at(&mid, kept, at_y).unwrap().turn, anchor.turn);
}

/// A node kept in view comes just inside, each way, and one in view
/// stays where it is.
#[test]
fn a_rect_is_kept_in_view_each_way() {
    let view = Viewport {
        width: 800.,
        height: 600.,
    };
    let rect = Rect {
        x: -50.,
        y: 1_000.,
        width: 100.,
        height: 40.,
    };
    let kept = keep_rect_in_view(Pan { x: 0., y: 0. }, rect, view, Safe::default());
    assert_eq!(rect.bottom() + kept.y, view.height - space::XL);
    let up = keep_rect_in_view(Pan { x: 0., y: -1_500. }, rect, view, Safe::default());
    assert_eq!(rect.y + up.y, space::XL);
    let fine = Pan { x: 0., y: -800. };
    assert_eq!(keep_rect_in_view(fine, rect, view, Safe::default()), fine);
}

/// Fit takes Near when the turn fits the room at Near, and Mid when it
/// does not, however long; it centres a turn that fits and shows the top
/// of one that does not. The room leaves the turn rail's at each side.
#[test]
fn fit_takes_near_when_the_turn_fits_else_mid() {
    let size = TextSize::DEFAULT;
    let near_m = TraceMetrics::at(Zoom::Near, size);
    let view = Viewport {
        width: 1_200.,
        height: 800.,
    };
    let room = fit_room(view, &near_m);
    assert!(room.width <= view.width - 2. * near_m.chrome.rail_w && room.height < view.height);
    let short = lay_out_turn(0, &column(1, 3), &near_m).frame;
    let long = lay_out_turn(0, &column(1, 30), &near_m).frame;
    assert_eq!(fit_step(short, room), Zoom::Near);
    assert_eq!(fit_step(long, room), Zoom::Mid);
    let wide = Rect {
        width: room.width + 1.,
        ..short
    };
    assert_eq!(fit_step(wide, room), Zoom::Mid, "too wide");
    // Centred when it fits; its top in view when not.
    let plane = lay_out(&of(vec![column(1, 30), column(2, 3)]), &near_m);
    let pan = centring(&plane, &near_m, 1, view).unwrap();
    let frame = plane.frames[1].rect;
    let top = frame.y + pan.y;
    assert!(
        (top - (view.height - frame.height - top)).abs() <= 1.,
        "centred"
    );
    let pan = centring(&plane, &near_m, 0, view).unwrap();
    assert_eq!(plane.frames[0].rect.y + pan.y, Safe::of(&near_m, false).top);
    assert!(centring(&plane, &near_m, 5, view).is_none());
}

/// The `Follow` chip's place: the newest at the view's foot when it was
/// out of view either way, and nothing moved when it is in view.
#[test]
fn following_now_brings_the_newest_into_view() {
    let metrics = default_metrics();
    let plane = lay_out(&of(vec![column(1, 12)]), &metrics);
    let view = Viewport {
        width: 800.,
        height: 600.,
    };
    let foot = plane.foot().unwrap();
    let at_top = Pan { x: 40., y: 0. };
    assert!(!newest_in_view(at_top, &plane, view));
    let now = follow_now(at_top, &plane, &metrics, view);
    assert!(newest_in_view(now, &plane, view));
    assert_eq!(foot + now.y, view.height - metrics.frame.pad);
    assert_eq!(now.x, 0.);
    let past = Pan {
        x: 0.,
        y: -foot - 300.,
    };
    assert!(newest_in_view(
        follow_now(past, &plane, &metrics, view),
        &plane,
        view
    ));
    assert_eq!(follow_now(now, &plane, &metrics, view), now);
}
