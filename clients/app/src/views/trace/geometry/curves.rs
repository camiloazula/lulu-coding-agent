//! The points an edge is drawn through: its middle, its two control
//! points, points along its curve, and the dashes of a line through them.

use super::Pt;

/// The middle of the edge from `start` to `end`: its curve leaves and
/// arrives upright, so at its middle it is half way across and half way
/// down.
#[must_use]
pub fn midpoint(start: Pt, end: Pt) -> Pt {
    Pt {
        x: f32::midpoint(start.x, end.x),
        y: f32::midpoint(start.y, end.y),
    }
}

/// The two control points of the edge from `start` to `end`: straight down
/// out of the port, and straight down into the next, so the edge leaves and
/// arrives upright.
#[must_use]
pub fn controls(start: Pt, end: Pt) -> (Pt, Pt) {
    let mid = f32::midpoint(start.y, end.y);
    (Pt { x: start.x, y: mid }, Pt { x: end.x, y: mid })
}

/// `samples + 1` points along the edge from `start` to `end`.
#[must_use]
pub fn along(start: Pt, end: Pt, samples: usize) -> Vec<Pt> {
    let (first_control, second_control) = controls(start, end);
    (0..=samples)
        .map(|step| {
            let share = step as f32 / samples.max(1) as f32;
            let rest = 1. - share;
            let (w0, w1, w2, w3) = (
                rest * rest * rest,
                3. * rest * rest * share,
                3. * rest * share * share,
                share * share * share,
            );
            Pt {
                x: w0 * start.x + w1 * first_control.x + w2 * second_control.x + w3 * end.x,
                y: w0 * start.y + w1 * first_control.y + w2 * second_control.y + w3 * end.y,
            }
        })
        .collect()
}

/// The dashes of a line through `points`: `on` drawn, `off` left out, the
/// pattern moved `offset` along it (a dash that moves forward with each tick).
#[must_use]
pub fn dashes(points: &[Pt], on: f32, off: f32, offset: f32) -> Vec<Vec<Pt>> {
    let period = on + off;
    if points.len() < 2 || on <= 0. || period <= 0. {
        return Vec::new();
    }
    // Where along the line, from its start, the pattern is: a dash begins at
    // every multiple of the period, shifted by the offset.
    let phase = offset.rem_euclid(period);
    let drawn = |at: f32| (at - phase).rem_euclid(period) < on;
    let mut out: Vec<Vec<Pt>> = Vec::new();
    let mut current: Vec<Pt> = Vec::new();
    let mut walked = 0.;
    for pair in points.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        let length = ((to.x - from.x).powi(2) + (to.y - from.y).powi(2)).sqrt();
        if length <= f32::EPSILON {
            continue;
        }
        // Cut the segment where the pattern turns on or off.
        let mut cuts = vec![0.];
        let mut next = walked - (walked - phase).rem_euclid(period);
        while next < walked + length {
            for edge in [next, next + on] {
                if edge > walked && edge < walked + length {
                    cuts.push(edge - walked);
                }
            }
            next += period;
        }
        cuts.push(length);
        cuts.sort_by(f32::total_cmp);
        for window in cuts.windows(2) {
            let (cut_from, cut_to) = (window[0], window[1]);
            if cut_to - cut_from <= f32::EPSILON {
                continue;
            }
            let point = |distance: f32| Pt {
                x: from.x + (to.x - from.x) * distance / length,
                y: from.y + (to.y - from.y) * distance / length,
            };
            if drawn(walked + f32::midpoint(cut_from, cut_to)) {
                if current.is_empty() {
                    current.push(point(cut_from));
                }
                current.push(point(cut_to));
            } else if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
        }
        walked += length;
    }
    if current.len() > 1 {
        out.push(current);
    }
    out
}
