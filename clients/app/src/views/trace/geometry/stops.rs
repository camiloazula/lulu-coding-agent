//! The arrows on the plane: the stops a key moves the choice along, the
//! card nearest a point, and where a node's caption goes.

use agent::turn::trace::{NodeId, NodeKind, TraceTurn};

use super::{Plane, Pt, Rect, Safe, Viewport};
use crate::theme::space;

/// A way an arrow key moves the choice on the plane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

/// A place an arrow key stops at: a card, an aside or a wait, by its turn,
/// its row in it and its middle across; a wait with the card its chip sits
/// over (the call it held, or the fold that holds that call).
#[derive(Debug, Clone, Copy)]
struct Stop {
    id: NodeId,
    turn: usize,
    row: usize,
    x: f32,
    aside: bool,
    over: Option<NodeId>,
}

/// Every card and aside of the plane as an arrow key's stops, and the
/// waits, each over its card: `↑` from a card goes onto the wait on the edge
/// into it, and `↓` from a wait back onto its card.
fn stops(plane: &Plane, turns: &[std::rc::Rc<TraceTurn>]) -> (Vec<Stop>, Vec<Stop>) {
    let row = |turn: usize, node: usize| {
        turns
            .get(turn)
            .and_then(|read| read.nodes.get(node))
            .map_or(0, |node| node.cell.row)
    };
    let cards = plane.nodes.iter().map(|card| Stop {
        id: card.id,
        turn: card.turn,
        row: row(card.turn, card.node),
        x: card.rect.centre_x(),
        aside: false,
        over: None,
    });
    let asides = plane.asides.iter().map(|chip| Stop {
        id: chip.ids[0],
        turn: chip.turn,
        row: row(chip.turn, chip.nodes[0]),
        x: chip.rect.centre_x(),
        aside: true,
        over: None,
    });
    // The card a wait's chip sits over: the call it held, or its fold.
    let over = |turn: usize, node: usize| {
        let wait = turns.get(turn)?.nodes.get(node)?;
        let NodeKind::Waiting { held, .. } = wait.kind else {
            return None;
        };
        plane
            .node(held)
            .map(|card| card.id)
            .or_else(|| wait.inside.filter(|fold| plane.node(*fold).is_some()))
    };
    let waits = plane.waits.iter().flat_map(|chip| {
        chip.ids
            .iter()
            .zip(&chip.nodes)
            .enumerate()
            .map(move |(at, (id, node))| Stop {
                id: *id,
                turn: chip.turn,
                row: row(chip.turn, *node),
                // The waits of one chip one after the other across.
                x: chip.centre.x + at as f32 * 0.01,
                aside: true,
                over: over(chip.turn, *node),
            })
    });
    (cards.chain(asides).collect(), waits.collect())
}

/// Where an arrow key `dir` takes the choice from `from` on `plane` (whose
/// turns, as read, are `turns`): `←→` to the next card or aside along its
/// row (from a wait, the next wait along); `↑↓` to the row above or under it
/// in its turn (past the turn's end, the first row of the next turn; before
/// its start, the last of the one before), to the card there nearest across,
/// the left one of two as near (so from the spine into a fan of three, the
/// middle call; of four, the left of the two in the middle). A wait sits
/// between two rows on the edge into its card: `↑` from that card goes onto
/// it, `↓` from it back onto the card, `↑` on up to the row above. `None`
/// where there is nothing that way.
#[must_use]
pub fn step_to(
    plane: &Plane,
    turns: &[std::rc::Rc<TraceTurn>],
    from: NodeId,
    dir: Dir,
) -> Option<NodeId> {
    let (all, waits) = stops(plane, turns);
    let here = all
        .iter()
        .chain(&waits)
        .find(|stop| stop.id == from)
        .copied()?;
    let nearest = |row: &[&Stop]| {
        row.iter()
            .min_by(|first, second| {
                let (da, db) = ((first.x - here.x).abs(), (second.x - here.x).abs());
                da.total_cmp(&db).then(first.x.total_cmp(&second.x))
            })
            .map(|stop| stop.id)
    };
    let on_edge = here.over.is_some();
    match dir {
        // Up from a card onto the wait on the edge into it.
        Dir::Up if !on_edge => {
            if let Some(wait) = waits.iter().find(|wait| wait.over == Some(here.id)) {
                return Some(wait.id);
            }
        }
        Dir::Down if on_edge => return here.over,
        _ => {}
    }
    match dir {
        Dir::Left | Dir::Right => {
            let row = if on_edge { &waits } else { &all };
            let along = row.iter().filter(|stop| {
                stop.turn == here.turn && stop.row == here.row && stop.id != here.id
            });
            if dir == Dir::Right {
                along
                    .filter(|stop| stop.x > here.x)
                    .min_by(|first, second| first.x.total_cmp(&second.x))
                    .map(|stop| stop.id)
            } else {
                along
                    .filter(|stop| stop.x < here.x)
                    .max_by(|first, second| first.x.total_cmp(&second.x))
                    .map(|stop| stop.id)
            }
        }
        Dir::Up | Dir::Down => {
            let cards_of = |turn: usize| -> Vec<&Stop> {
                all.iter()
                    .filter(|stop| stop.turn == turn && !stop.aside)
                    .collect()
            };
            let down = dir == Dir::Down;
            let mine = cards_of(here.turn);
            let next_row = mine
                .iter()
                .map(|stop| stop.row)
                .filter(|row| {
                    if down {
                        *row > here.row
                    } else {
                        *row < here.row
                    }
                })
                .reduce(|first, second| {
                    if down {
                        first.min(second)
                    } else {
                        first.max(second)
                    }
                });
            let row: Vec<&Stop> = if let Some(row) = next_row {
                mine.into_iter().filter(|stop| stop.row == row).collect()
            } else {
                // On into the next turn's first row, or the last row of
                // the one before.
                let at = plane
                    .frames
                    .iter()
                    .position(|frame| frame.turn == here.turn)?;
                let other = if down { at + 1 } else { at.checked_sub(1)? };
                let turn = plane.frames.get(other)?.turn;
                let theirs = cards_of(turn);
                let edge = if down {
                    theirs.iter().map(|stop| stop.row).min()
                } else {
                    theirs.iter().map(|stop| stop.row).max()
                }?;
                theirs.into_iter().filter(|stop| stop.row == edge).collect()
            };
            nearest(&row)
        }
    }
}

/// The card nearest `at` (a point of the plane): where an arrow key starts
/// when nothing is chosen.
#[must_use]
pub fn nearest_card(plane: &Plane, at: Pt) -> Option<NodeId> {
    plane
        .nodes
        .iter()
        .min_by(|first, second| {
            let gap = |rect: Rect| {
                let (dx, dy) = (rect.centre_x() - at.x, rect.y + rect.height / 2. - at.y);
                dx * dx + dy * dy
            };
            gap(first.rect).total_cmp(&gap(second.rect))
        })
        .map(|card| card.id)
}

/// The room a caption keeps from the plane's edges, and from its node.
pub const CAPTION_GAP: f32 = space::MEDIUM;

/// Where a caption `width` by `height` sits for a node drawn at `node` (in the
/// view's own pixels, its top left at 0, 0) in a view of `view` whose `safe`
/// part is clear of the controls and the turn rail: to the node's right, its top
/// level with the node's; to its left when there is no room on the right;
/// under it when there is room at neither side (a narrow plane), and over it
/// when there is no room under it either, so it never covers its node. It
/// is held inside the safe part, [`CAPTION_GAP`] from its edges.
#[must_use]
pub fn caption_at(node: Rect, width: f32, height: f32, view: Viewport, safe: Safe) -> Pt {
    let right_edge = view.width - safe.right.max(0.) - CAPTION_GAP;
    let (top_edge, foot) = (safe.top.max(CAPTION_GAP), view.height - CAPTION_GAP);
    let right = node.right() + CAPTION_GAP;
    let left = node.x - CAPTION_GAP - width;
    let (x, y) = if right + width <= right_edge {
        (right, node.y)
    } else if left >= CAPTION_GAP {
        (left, node.y)
    } else {
        let under = node.bottom() + CAPTION_GAP;
        if under + height <= foot {
            (node.x, under)
        } else {
            (node.x, node.y - CAPTION_GAP - height)
        }
    };
    Pt {
        x: x.min(right_edge - width).max(CAPTION_GAP).round(),
        y: y.min(foot - height).max(top_edge).round(),
    }
}
