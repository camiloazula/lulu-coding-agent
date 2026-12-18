//! The pan and the view: how far the plane is moved, the room it is seen
//! in and the part of it kept clear of the controls, where it opens, how it
//! follows a turn, how far it may go, how a step of zoom keeps the reader's
//! place, and where Fit puts a turn.

use super::{Plane, Rect, TraceMetrics, Zoom};
use crate::theme::space;

/// How far the plane is moved: the spine's offset from the middle of the
/// view, across, and the plane's top's offset from the view's top, down.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pan {
    pub x: f32,
    pub y: f32,
}

/// The size of the part of the window the plane is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
}

/// The least of the plane that stays in view at any pan, each way.
pub(super) const KEEP: f32 = 80.;

/// `pan` held so that some of what the plane holds stays in view: the
/// session is never lost off screen.
#[must_use]
pub fn clamp(pan: Pan, bounds: Rect, view: Viewport) -> Pan {
    let keep_x = KEEP.min(view.width / 4.);
    let keep_y = KEEP.min(view.height / 4.);
    // Across, the spine is at the view's middle with no pan.
    let half = view.width / 2.;
    let (least_x, most_x) = (-half + keep_x - bounds.right(), half - keep_x - bounds.x);
    let (least_y, most_y) = (keep_y - bounds.bottom(), view.height - keep_y - bounds.y);
    Pan {
        x: pan
            .x
            .clamp(least_x.min(most_x), most_x.max(least_x))
            .round(),
        y: pan
            .y
            .clamp(least_y.min(most_y), most_y.max(least_y))
            .round(),
    }
}

/// The room left over a frame's top when it is brought into view: the one row
/// of the plane's controls (the `Search nodes` field at the left, `Fit turn`
/// and the zoom control at the right) and a gap under it, so the frame's
/// border and title are never under any of them.
fn top_room(metrics: &TraceMetrics) -> f32 {
    space::MEDIUM + metrics.chrome.control_h + space::SMALL
}

/// The part of a view that content is placed in, clear of what is drawn over
/// the plane: the row of controls at its top and, when the turn rail is
/// drawn, the rail's room at its right.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Safe {
    /// Kept free at the view's top.
    pub top: f32,
    /// Kept free at the view's right.
    pub right: f32,
}

impl Safe {
    /// The safe area at `metrics`, the turn rail drawn or not.
    #[must_use]
    pub fn of(metrics: &TraceMetrics, rail: bool) -> Self {
        Self {
            top: top_room(metrics),
            right: if rail { metrics.chrome.rail_w } else { 0. },
        }
    }
}

/// The spine in the middle and the last turn's top in view.
fn last_top(plane: &Plane, metrics: &TraceMetrics) -> Pan {
    let top = plane.frames.last().map_or(0., |frame| frame.rect.y);
    Pan {
        x: 0.,
        y: (top_room(metrics) - top).round(),
    }
}

/// Where the plane opens in a view of `view`: the spine in the middle and
/// the last turn's top in view; the whole session from its top when it all
/// fits.
#[must_use]
pub fn opening(plane: &Plane, metrics: &TraceMetrics, view: Viewport) -> Pan {
    if plane.bounds.height + top_room(metrics) + metrics.frame.pad <= view.height {
        return Pan {
            x: 0.,
            y: (top_room(metrics) - plane.bounds.y).round(),
        };
    }
    last_top(plane, metrics)
}

/// Whether the whole session is as tall as a view of `view`, or less, when it
/// is placed from its top.
#[must_use]
pub fn fits_tall(plane: &Plane, metrics: &TraceMetrics, view: Viewport) -> bool {
    plane.bounds.height + top_room(metrics) + metrics.frame.pad <= view.height
}

/// Whether the whole session is in a view of `view` when it is placed from
/// its top.
#[must_use]
pub fn fits(plane: &Plane, metrics: &TraceMetrics, view: Viewport) -> bool {
    fits_tall(plane, metrics, view) && plane.bounds.width <= view.width
}

/// `pan`, moved across just so far that `rect` is inside the view's `safe`
/// part with [`KEEP`] to spare at each side, when it is wide enough for that.
#[must_use]
pub fn keep_in_view(pan: Pan, rect: Rect, view: Viewport, safe: Safe) -> Pan {
    let width = (view.width - safe.right).max(0.);
    let spare = KEEP.min(((width - rect.width) / 2.).max(0.));
    let left = view.width / 2. + rect.x + pan.x;
    let right = left + rect.width;
    let x = if right > width - spare {
        pan.x - (right - (width - spare))
    } else if left < spare {
        pan.x + (spare - left)
    } else {
        pan.x
    };
    Pan {
        x: x.round(),
        y: pan.y,
    }
}

/// Where the plane shows turn `turn` (from 0): the spine in the middle, the
/// turn's top in view. `None` for a turn it does not hold.
#[must_use]
pub fn revealing(plane: &Plane, metrics: &TraceMetrics, turn: usize) -> Option<Pan> {
    let frame = plane.frames.get(turn)?;
    Some(Pan {
        x: 0.,
        y: (top_room(metrics) - frame.rect.y).round(),
    })
}

/// Where the plane is while it follows the turn, from `pan`: where it was
/// while the newest of the last turn (its foot) is in view; else moved up
/// just as far as puts that foot at the view's foot. It never moves for what
/// is already in view, and never takes the turn's top (its title) under the
/// controls while its newest card is whole in view with the turn's top
/// under them: the frame's own room at its foot may go past the view's foot
/// instead.
#[must_use]
pub fn follow(pan: Pan, plane: &Plane, metrics: &TraceMetrics, view: Viewport) -> Pan {
    let Some(frame) = plane.frames.last().map(|frame| frame.rect) else {
        return pan;
    };
    let foot = frame.bottom();
    let room = view.height - metrics.frame.pad;
    if foot + pan.y <= room {
        return pan;
    }
    let to_foot = room - foot;
    // The turn's top under the controls, its newest card (above the frame's
    // room at its foot) still whole in view.
    let to_top = top_room(metrics) - frame.y;
    let newest = foot - metrics.frame.pad;
    let y = if to_top > to_foot && to_top <= pan.y && newest + to_top <= view.height {
        to_top
    } else {
        to_foot
    };
    Pan {
        x: pan.x,
        y: y.round(),
    }
}

/// Whether the newest of the plane (the last turn's foot) is in view at
/// `pan`.
#[must_use]
pub fn newest_in_view(pan: Pan, plane: &Plane, view: Viewport) -> bool {
    plane.foot().is_none_or(|foot| {
        let at = foot + pan.y;
        at >= 0. && at <= view.height
    })
}

/// Where the plane is when it is asked to follow again (the `Follow` chip):
/// the spine in the middle, the newest at the view's foot, or the plane as
/// it was when the newest is in view already.
#[must_use]
pub fn follow_now(pan: Pan, plane: &Plane, metrics: &TraceMetrics, view: Viewport) -> Pan {
    if newest_in_view(pan, plane, view) {
        return pan;
    }
    let Some(foot) = plane.foot() else {
        return pan;
    };
    let room = view.height - metrics.frame.pad;
    Pan {
        x: 0.,
        y: (room - foot).round().min(top_room(metrics)),
    }
}

/// The part of the plane a view of `view` shows at `pan`, in the plane's
/// pixels.
#[must_use]
pub fn visible(pan: Pan, view: Viewport) -> Rect {
    Rect {
        x: -view.width / 2. - pan.x,
        y: -pan.y,
        width: view.width,
        height: view.height,
    }
}

/// A place on the plane kept across a step of zoom: turn `turn` (its place
/// in [`Plane::frames`]), `share` of the way down its frame, at `at_y` down
/// the view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    pub turn: usize,
    pub share: f32,
    pub at_y: f32,
}

/// The place under `at_y` down a view at `pan`: the turn there and how far
/// down it.
#[must_use]
pub fn anchor_at(plane: &Plane, pan: Pan, at_y: f32) -> Option<Anchor> {
    let y = at_y - pan.y;
    let turn = plane.frame_at(y)?;
    let frame = plane.frames[turn].rect;
    let share = if frame.height > 0. {
        ((y - frame.y) / frame.height).clamp(0., 1.)
    } else {
        0.
    };
    Some(Anchor { turn, share, at_y })
}

/// Where the plane puts `anchor` back where it was: the same share of the
/// same turn at the same place down the view, the spine in the middle.
#[must_use]
pub fn anchored(plane: &Plane, anchor: Anchor) -> Option<Pan> {
    let frame = plane.frames.get(anchor.turn)?.rect;
    Some(Pan {
        x: 0.,
        y: (anchor.at_y - (frame.y + anchor.share * frame.height)).round(),
    })
}

/// `pan`, moved each way just so far that `rect` is in the view's `safe` part
/// (under its controls, clear of the turn rail) with room to spare, when it is
/// large enough for that.
#[must_use]
pub fn keep_rect_in_view(pan: Pan, rect: Rect, view: Viewport, safe: Safe) -> Pan {
    let pan = keep_in_view(pan, rect, view, safe);
    let spare = space::XL.min(((view.height - safe.top - rect.height) / 2.).max(0.));
    let top = rect.y + pan.y;
    let y = if top + rect.height > view.height - spare {
        pan.y - (top + rect.height - (view.height - spare))
    } else if top < safe.top.max(spare) {
        pan.y + (safe.top.max(spare) - top)
    } else {
        pan.y
    };
    Pan {
        x: pan.x,
        y: y.round(),
    }
}

/// The room a turn is fitted into in a view of `view`: the view less the
/// turn rail's room at its right, kept off both sides so the spine stays in
/// the middle, and the row of controls over and under.
#[must_use]
pub fn fit_room(view: Viewport, metrics: &TraceMetrics) -> Viewport {
    Viewport {
        width: (view.width - 2. * metrics.chrome.rail_w).max(0.),
        height: (view.height - 2. * top_room(metrics)).max(0.),
    }
}

/// The step Fit puts a turn at: Near when its frame at Near (`near`) fits
/// `room`, else Mid, whether or not it fits there. Far is never fitted to:
/// it draws no node.
#[must_use]
pub fn fit_step(near: Rect, room: Viewport) -> Zoom {
    if near.width <= room.width && near.height <= room.height {
        Zoom::Near
    } else {
        Zoom::Mid
    }
}

/// Where the plane shows the stretch of it from `top` to `foot` down: the
/// spine in the middle, the stretch in the middle of the view when it fits
/// between the rows of controls, else its top under them.
#[must_use]
pub fn spanning(metrics: &TraceMetrics, top: f32, foot: f32, view: Viewport) -> Pan {
    let height = (foot - top).max(0.);
    let y = if height + 2. * top_room(metrics) <= view.height {
        (view.height - height) / 2. - top
    } else {
        top_room(metrics) - top
    };
    Pan {
        x: 0.,
        y: y.round(),
    }
}

/// Where the plane shows turn `turn` fitted: the spine in the middle, the
/// frame in the middle of the view when it fits it, else its top in view.
#[must_use]
pub fn centring(plane: &Plane, metrics: &TraceMetrics, turn: usize, view: Viewport) -> Option<Pan> {
    let frame = plane.frames.get(turn)?.rect;
    let y = if frame.height + 2. * top_room(metrics) <= view.height {
        (view.height - frame.height) / 2. - frame.y
    } else {
        top_room(metrics) - frame.y
    };
    Some(Pan {
        x: 0.,
        y: y.round(),
    })
}
