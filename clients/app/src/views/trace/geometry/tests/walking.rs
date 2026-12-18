//! The arrow keys' walk of the plane, a caption's place, the part clear of the controls.

use super::*;

/// A turn of rows: You on the spine, a fan of `fan` calls, a node on the
/// spine, a fan of four, the end; and an aside in the first fan's row.
fn rows(first: u64, fan: usize) -> TraceTurn {
    let mut nodes = vec![node(first, NodeKind::You, 0, Lane::Spine)];
    for at in 0..fan {
        nodes.push(node(
            first + 1 + at as u64,
            NodeKind::Hook,
            1,
            Lane::Fan { at, of: fan },
        ));
    }
    nodes.push(node(first + 10, NodeKind::You, 2, Lane::Spine));
    for at in 0..4 {
        nodes.push(node(
            first + 20 + at as u64,
            NodeKind::Hook,
            3,
            Lane::Fan { at, of: 4 },
        ));
    }
    nodes.push(node(
        first + 30,
        NodeKind::End(TurnStatus::Done),
        4,
        Lane::Spine,
    ));
    nodes.push(node(
        first + 40,
        NodeKind::Context(ContextAside::Cut),
        1,
        Lane::Aside { at: 0 },
    ));
    turn(nodes, &[])
}

/// `↓` from the spine into a fan of three goes to its middle call, into
/// a fan of four to the left of the two in the middle; `←→` go along the
/// row, its aside last; `↑↓` keep the column nearest across; past the
/// end of a turn they go on into the next and back.
#[test]
fn arrow_keys_walk_the_spine_the_fans_and_the_turns() {
    let turns = vec![
        std::rc::Rc::new(rows(100, 3)),
        std::rc::Rc::new(rows(200, 3)),
    ];
    let plane = lay_out(
        &of(turns.iter().map(|turn| (**turn).clone()).collect()),
        &default_metrics(),
    );
    let go = |from: u64, dir: Dir| step_to(&plane, &turns, NodeId(from), dir).map(|id| id.0);
    assert_eq!(go(100, Dir::Down), Some(102), "the middle of three");
    assert_eq!(go(102, Dir::Right), Some(103));
    assert_eq!(go(103, Dir::Right), Some(140), "the aside last");
    assert_eq!(go(140, Dir::Right), None);
    assert_eq!(go(102, Dir::Left), Some(101));
    assert_eq!(go(101, Dir::Left), None);
    assert_eq!(go(103, Dir::Down), Some(110), "the spine under the fan");
    assert_eq!(go(110, Dir::Down), Some(121), "the left of the middle two");
    assert_eq!(go(123, Dir::Up), Some(110));
    assert_eq!(go(120, Dir::Down), Some(130), "the end");
    assert_eq!(go(130, Dir::Down), Some(200), "on into the next turn");
    assert_eq!(go(200, Dir::Up), Some(130), "and back");
    assert_eq!(go(100, Dir::Up), None, "nothing before the first turn");
    assert_eq!(go(230, Dir::Down), None, "nor after the last");
    assert_eq!(
        go(140, Dir::Down),
        Some(110),
        "from an aside, the nearest card"
    );
    assert_eq!(go(999, Dir::Down), None, "not drawn");
    // With nothing chosen, the card nearest a point.
    let you = at(&plane, 110);
    assert_eq!(
        nearest_card(
            &plane,
            Pt {
                x: you.centre_x(),
                y: you.y + 1.
            }
        ),
        Some(NodeId(110))
    );
}

/// A wait sits between two rows on the edge into its card: `↑` from the
/// card goes onto it (the first of a chip of two), `←→` along the chip's
/// waits, `↓` back onto the card, `↑` on up to the row above; a card
/// with no wait over it goes straight up. A wait on a folded call is
/// over its fold.
#[test]
fn arrow_keys_reach_the_waits() {
    let mut folded = node(9, NodeKind::Hook, 2, Lane::Fan { at: 0, of: 6 });
    folded.inside = Some(NodeId(8));
    let mut on_folded = node(
        10,
        NodeKind::Waiting {
            held: NodeId(9),
            asked: agent::turn::trace::Asked::default(),
        },
        2,
        Lane::OnEdge,
    );
    on_folded.inside = Some(NodeId(8));
    let nodes = vec![
        node(1, NodeKind::You, 0, Lane::Spine),
        node(2, NodeKind::Hook, 1, Lane::Fan { at: 0, of: 2 }),
        node(3, NodeKind::Hook, 1, Lane::Fan { at: 1, of: 2 }),
        node(
            4,
            NodeKind::Waiting {
                held: NodeId(3),
                asked: agent::turn::trace::Asked::default(),
            },
            1,
            Lane::OnEdge,
        ),
        node(
            5,
            NodeKind::Waiting {
                held: NodeId(3),
                asked: agent::turn::trace::Asked::default(),
            },
            1,
            Lane::OnEdge,
        ),
        node(
            8,
            NodeKind::Fold {
                calls: vec![NodeId(9)],
            },
            2,
            Lane::Spine,
        ),
        folded,
        on_folded,
    ];
    let turns = vec![std::rc::Rc::new(turn(nodes, &[]))];
    let plane = lay_out(
        &of(turns.iter().map(|turn| (**turn).clone()).collect()),
        &default_metrics(),
    );
    let go = |from: u64, dir: Dir| step_to(&plane, &turns, NodeId(from), dir).map(|id| id.0);
    assert_eq!(go(3, Dir::Up), Some(4), "onto the wait over it");
    assert_eq!(go(4, Dir::Right), Some(5), "along its chip");
    assert_eq!(go(5, Dir::Right), None);
    assert_eq!(go(5, Dir::Left), Some(4));
    assert_eq!(go(4, Dir::Down), Some(3), "back onto its card");
    assert_eq!(go(5, Dir::Down), Some(3));
    assert_eq!(go(4, Dir::Up), Some(1), "on up to the row above");
    assert_eq!(go(2, Dir::Up), Some(1), "no wait over it");
    assert_eq!(go(2, Dir::Down), Some(8), "past the waits, to the cards");
    assert_eq!(go(8, Dir::Up), Some(10), "the wait on a folded call");
    assert_eq!(go(10, Dir::Down), Some(8));
}

/// A caption sits to its node's right, to its left when there is no
/// room (the rail's room kept), under it when there is room at neither
/// side, over it at the plane's foot, and never leaves the safe part of
/// the plane.
#[test]
fn a_caption_sits_right_else_left_else_under_and_inside() {
    let view = Viewport {
        width: 1_000.,
        height: 600.,
    };
    let card = |x: f32, y: f32| Rect {
        x,
        y,
        width: 222.,
        height: 56.,
    };
    let open = Safe::default();
    let rail = |right: f32| Safe { top: 0., right };
    let (frame_width, frame_height) = (248., 120.);
    let right = caption_at(card(100., 100.), frame_width, frame_height, view, open);
    assert_eq!(right, Pt { x: 334., y: 100. }, "to its right, level");
    let left = caption_at(
        card(600., 100.),
        frame_width,
        frame_height,
        view,
        rail(100.),
    );
    assert_eq!(
        left,
        Pt { x: 340., y: 100. },
        "the rail's room kept: to its left"
    );
    let narrow = Viewport {
        width: 400.,
        height: 600.,
    };
    let under = caption_at(card(90., 100.), frame_width, frame_height, narrow, open);
    assert_eq!(under, Pt { x: 90., y: 168. }, "under it");
    // A node at a narrow plane's foot: the caption goes over it, never
    // over the node.
    let foot = card(90., 500.);
    let over = caption_at(foot, frame_width, frame_height, narrow, open);
    assert_eq!(
        over,
        Pt {
            x: 90.,
            y: 500. - CAPTION_GAP - frame_height
        }
    );
    assert!(over.y + frame_height <= foot.y, "clear of its node");
    // A node at the foot of a wide plane, beside: held inside.
    let low = caption_at(card(100., 560.), frame_width, frame_height, view, open);
    assert_eq!(low.y, 600. - CAPTION_GAP - frame_height);
    // A node at the right edge of a narrow plane with the rail: under
    // it, clear of the rail.
    let edge = caption_at(
        card(300., 100.),
        frame_width,
        frame_height,
        narrow,
        rail(90.),
    );
    assert!(edge.x + frame_width <= narrow.width - 90. - CAPTION_GAP && edge.x >= CAPTION_GAP);
    // Under the controls at the top.
    let top = caption_at(
        card(100., 10.),
        frame_width,
        frame_height,
        view,
        Safe {
            top: 48.,
            right: 0.,
        },
    );
    assert_eq!(top.y, 48.);
    for node in [card(-50., -40.), card(900., 700.), card(400., 300.)] {
        for view in [view, narrow] {
            let at = caption_at(node, frame_width, frame_height, view, rail(80.));
            assert!(
                at.x >= CAPTION_GAP && at.x + frame_width <= view.width - 80. - CAPTION_GAP + 0.5
            );
            assert!(at.y >= CAPTION_GAP && at.y + frame_height <= view.height - CAPTION_GAP + 0.5);
        }
    }
}

/// The safe part: under the controls' row at the top, clear of the turn
/// rail at the right when it is drawn; a chosen card is kept whole inside it,
/// and the plane opens with the first frame's top under the controls.
#[test]
fn the_safe_part_is_under_the_controls_and_clear_of_the_rail() {
    let metrics = default_metrics();
    let without = Safe::of(&metrics, false);
    let with = Safe::of(&metrics, true);
    assert_eq!(
        without.top,
        space::MEDIUM + metrics.chrome.control_h + space::SMALL
    );
    assert_eq!(without.right, 0.);
    assert_eq!(with.right, metrics.chrome.rail_w);
    let view = Viewport {
        width: 800.,
        height: 600.,
    };
    // A card under the rail: it comes left, whole and clear of it.
    let rect = Rect {
        x: 250.,
        y: 100.,
        width: 222.,
        height: 56.,
    };
    let kept = keep_rect_in_view(Pan::default(), rect, view, with);
    let right = view.width / 2. + rect.right() + kept.x;
    assert!(right <= view.width - with.right, "{kept:?}");
    // A card under the controls: it comes down under them.
    let high = Rect { y: -20., ..rect };
    let kept = keep_rect_in_view(Pan::default(), high, view, with);
    assert!(high.y + kept.y >= with.top, "{kept:?}");
    // The plane opens with its first frame under the controls.
    let plane = lay_out(
        &of(vec![turn(
            vec![node(1, NodeKind::You, 0, Lane::Spine)],
            &[],
        )]),
        &metrics,
    );
    let pan = opening(&plane, &metrics, view);
    assert!(plane.frames[0].rect.y + pan.y >= without.top);
    // A session only too wide for the view is as tall as it, not in it.
    let narrow = Viewport {
        width: 100.,
        height: 600.,
    };
    assert!(fits_tall(&plane, &metrics, narrow) && !fits(&plane, &metrics, narrow));
}
