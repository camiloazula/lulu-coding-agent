//! Every size the plane is laid out with, and one layout, as digests to
//! the bit: a cut of the layout or of the sizes into parts moves
//! statements, never a sum, and these say so. Each digest is FNV-1a over
//! the values' bits, in a fixed order written out by hand (not through
//! `Debug`, so that a field renamed or grouped keeps its digest). A digest
//! of `0` prints the one the code makes, to take as the constant.

use super::*;

/// FNV-1a, 64 bits, over `values`' bits in order.
fn digest(values: impl IntoIterator<Item = f32>) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for value in values {
        for byte in value.to_bits().to_le_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

/// The thirty sizes of `metrics`, its step first, in their order of
/// declaration.
fn sizes(metrics: &TraceMetrics) -> [f32; 30] {
    let step = match metrics.zoom {
        Zoom::Near => 0.,
        Zoom::Mid => 1.,
        Zoom::Far => 2.,
    };
    [
        step,
        metrics.node_w,
        metrics.node_h,
        metrics.pad_x,
        metrics.pad_y,
        metrics.tile,
        metrics.line_gap,
        metrics.frame.row_gap,
        metrics.frame.col_gap,
        metrics.frame.pad,
        metrics.frame.top,
        metrics.frame.gap,
        metrics.frame.notice_w,
        metrics.frame.notice_h,
        metrics.chip_h,
        metrics.wait_w,
        metrics.aside_w,
        metrics.port,
        metrics.dot_pitch,
        metrics.far.width,
        metrics.far.height,
        metrics.far.lane_h,
        metrics.far.lane_gap,
        metrics.far.lane_label_w,
        metrics.far.track_h,
        metrics.chrome.rail_w,
        metrics.chrome.control_h,
        metrics.chrome.caption_w,
        metrics.chrome.controls_w,
        metrics.chrome.find_least_w,
    ]
}

/// The sizes at every step and every text size, and the track's width each
/// derives.
const METRICS_DIGEST: u64 = 0x8a8a_798b_ecb7_cddc;

#[test]
fn every_size_of_every_step_and_text_size_is_as_it_was() {
    let mut values = Vec::new();
    for zoom in [Zoom::Near, Zoom::Mid, Zoom::Far] {
        for px in TextSize::RANGE {
            let metrics = TraceMetrics::at(zoom, TextSize::new(px).expect("in range"));
            values.extend(sizes(&metrics));
            values.push(metrics.track_w());
        }
    }
    let made = digest(values);
    assert_ne!(METRICS_DIGEST, 0, "the digest is {made:#x}");
    assert_eq!(made, METRICS_DIGEST, "a size moved");
}

/// A rectangle's four numbers.
fn rect(rect: Rect) -> [f32; 4] {
    [rect.x, rect.y, rect.width, rect.height]
}

/// Every place of `plane`, list by list, in its order: the frames, the
/// cards, the edges, the waits, the asides, the notices and the bounds.
fn places(plane: &Plane) -> Vec<f32> {
    let mut values = Vec::new();
    for frame in &plane.frames {
        values.extend(rect(frame.rect));
    }
    for card in &plane.nodes {
        values.extend(rect(card.rect));
        values.push(if card.has_in { 1. } else { 0. });
        values.push(if card.has_out { 1. } else { 0. });
    }
    for edge in &plane.edges {
        values.extend([edge.start.x, edge.start.y, edge.end.x, edge.end.y]);
        values.push(if edge.live { 1. } else { 0. });
    }
    for chip in plane.waits.iter().chain(&plane.asides) {
        values.extend([chip.centre.x, chip.centre.y]);
        values.extend(rect(chip.rect));
    }
    for notice in &plane.notices {
        values.extend(rect(*notice));
    }
    values.extend(rect(plane.bounds));
    values
}

/// A turn of nine nodes: your message with a hook aside it, a fan of
/// three with a wait on the edge into the middle one, a running request
/// with a cut aside it, and an answer; then a saved turn of one.
fn fan_of_nine() -> Trace {
    let fan = |id, at| node(id, NodeKind::Thinking, 1, Lane::Fan { at, of: 3 });
    let mut running = node(7, NodeKind::Thinking, 2, Lane::Spine);
    running.status = NodeStatus::Running;
    let first = turn(
        vec![
            node(1, NodeKind::You, 0, Lane::Spine),
            node(2, NodeKind::Hook, 0, Lane::Aside { at: 0 }),
            fan(3, 0),
            fan(4, 1),
            fan(5, 2),
            node(
                6,
                NodeKind::Waiting {
                    held: NodeId(4),
                    asked: agent::turn::trace::Asked::default(),
                },
                1,
                Lane::OnEdge,
            ),
            running,
            node(
                8,
                NodeKind::Context(ContextAside::Cut),
                2,
                Lane::Aside { at: 0 },
            ),
            node(9, NodeKind::Thinking, 3, Lane::Spine),
        ],
        &[(1, 3), (1, 4), (1, 5), (3, 7), (4, 7), (5, 7), (7, 9)],
    );
    let mut saved = turn(vec![node(10, NodeKind::You, 0, Lane::Spine)], &[]);
    saved.saved = true;
    of(vec![first, saved])
}

/// What the fan of nine is drawn as at Near: two frames, seven cards
/// (the wait and the two asides are chips), its edges, one wait, two
/// asides and the saved turn's quiet row.
const COUNTS: [usize; 6] = [2, 7, 7, 1, 2, 1];

/// The fan of nine laid out at every step, at the default text size and
/// the largest.
const LAYOUT_DIGEST: u64 = 0x14ea_cf04_22f5_9215;

#[test]
fn the_fan_of_nine_is_laid_out_where_it_was() {
    let trace = fan_of_nine();
    let near = lay_out(&trace, &TraceMetrics::at(Zoom::Near, TextSize::DEFAULT));
    let counts = [
        near.frames.len(),
        near.nodes.len(),
        near.edges.len(),
        near.waits.len(),
        near.asides.len(),
        near.notices.len(),
    ];
    assert_eq!(
        counts, COUNTS,
        "frames, cards, edges, waits, asides, notices"
    );
    let mut values = Vec::new();
    for zoom in [Zoom::Near, Zoom::Mid, Zoom::Far] {
        for size in [TextSize::DEFAULT, TextSize::MAX] {
            values.extend(places(&lay_out(&trace, &TraceMetrics::at(zoom, size))));
        }
    }
    let made = digest(values);
    assert_ne!(LAYOUT_DIGEST, 0, "the digest is {made:#x}");
    assert_eq!(made, LAYOUT_DIGEST, "a place moved");
}
