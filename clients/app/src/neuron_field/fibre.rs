//! A fibre of the field, a dendrite, a branch of one or an axon: its
//! shape, and how the field grows each.

use super::{half_circle, measure, ribbon, At, NeuronField, Rng, DEPTHS};

/// A fibre: a dendrite, a branch of one, or an axon.
#[derive(Debug, Clone, PartialEq)]
pub struct Fibre {
    /// Its depth.
    pub depth: usize,
    /// The cell an axon reaches; a dendrite reaches none.
    pub to: Option<usize>,
    /// The points along its middle.
    pub points: Vec<At>,
    /// How wide it is at each point.
    pub widths: Vec<f32>,
    /// How far along it each point is.
    pub along: Vec<f32>,
    /// The branches that leave it, and how far along.
    pub branches: Vec<(f32, usize)>,
    /// How lit it is by the signals that crossed it.
    pub heat: f32,
}

impl Fibre {
    /// How long it is.
    #[must_use]
    pub fn length(&self) -> f32 {
        self.along.last().copied().unwrap_or(0.)
    }

    /// Whether it is an axon.
    #[must_use]
    pub const fn is_axon(&self) -> bool {
        self.to.is_some()
    }

    /// Where it is `distance` along.
    #[must_use]
    pub fn point_at(&self, distance: f32) -> At {
        let Some(&first) = self.points.first() else {
            return [0., 0.];
        };
        let at = self
            .along
            .iter()
            .position(|&along| along >= distance)
            .unwrap_or(self.along.len().saturating_sub(1));
        if at == 0 {
            return first;
        }
        let (from, to) = (self.along[at - 1], self.along[at]);
        let share = if to > from {
            ((distance - from) / (to - from)).clamp(0., 1.)
        } else {
            0.
        };
        let (before, after) = (self.points[at - 1], self.points[at]);
        [
            before[0] + (after[0] - before[0]) * share,
            before[1] + (after[1] - before[1]) * share,
        ]
    }

    /// Its outline, as a closed polygon, `inset` in from its edge on every
    /// side: the side to the left of its way out, a round cap at its end, the
    /// other side back, and a round cap at its start. Every outline turns the
    /// same way, so overlapping outlines fill as one. Where it is thinner
    /// than twice the inset it stops; one with nothing left is empty.
    #[must_use]
    pub fn outline(&self, inset: f32) -> Vec<At> {
        let half: Vec<f32> = self
            .widths
            .iter()
            .map(|width| (width - 2. * inset) / 2.)
            .take_while(|half| *half > 0.1)
            .collect();
        let count = half.len();
        if count < 2 {
            return Vec::new();
        }
        let points = &self.points[..count];
        let normal = |at: usize| {
            let before = points[at.saturating_sub(1)];
            let after = points[(at + 1).min(count - 1)];
            let (dx, dy) = (after[0] - before[0], after[1] - before[1]);
            let norm = dx.hypot(dy).max(1e-4);
            [-dy / norm, dx / norm]
        };
        let mut outline = Vec::with_capacity(count * 2 + 8);
        for (at, point) in points.iter().enumerate() {
            let n = normal(at);
            outline.push([point[0] + n[0] * half[at], point[1] + n[1] * half[at]]);
        }
        let round = DEPTHS[self.depth].end_points;
        half_circle(
            &mut outline,
            points[count - 1],
            normal(count - 1),
            half[count - 1],
            round,
        );
        for (at, point) in points.iter().enumerate().rev() {
            let n = normal(at);
            outline.push([point[0] - n[0] * half[at], point[1] - n[1] * half[at]]);
        }
        let n = normal(0);
        half_circle(&mut outline, points[0], [-n[0], -n[1]], half[0], round);
        outline
    }
}

impl Fibre {
    /// Its [`Self::outline`] as triangles: a strip down its length, and a fan
    /// over each cap. No two need be apart: the field is painted in solid
    /// colours, where an overlap does not show, so nothing is spent on
    /// finding where outlines cross.
    #[must_use]
    pub fn triangles(&self, inset: f32) -> Vec<[At; 3]> {
        ribbon(&self.outline(inset), DEPTHS[self.depth].end_points)
    }
}

/// What a dendrite or a branch grows from: the cell that owns it, where it
/// leaves and at what angle, how wide it starts, how long it runs, and how
/// many forks it is from the cell (0 for a dendrite).
pub(super) struct Branch {
    pub(super) owner: usize,
    pub(super) from: At,
    pub(super) angle: f32,
    pub(super) width: f32,
    pub(super) length: f32,
    pub(super) generation: usize,
}

impl NeuronField {
    /// One dendrite of cell `owner`, and its branches: their indexes go on
    /// the cell's list, and the dendrite's is returned.
    pub(super) fn grow(&mut self, branch: Branch, rng: &mut Rng) -> usize {
        let Branch {
            owner,
            from,
            angle,
            width,
            length,
            generation,
        } = branch;
        let (depth, radius) = (self.neurons[owner].depth, self.neurons[owner].radius);
        let thinnest = DEPTHS[depth].thinnest;
        let step = (radius * 0.45).max(DEPTHS[depth].step);
        let count = ((length / step).round() as usize).max(3);
        let index = self.fibres.len();
        self.fibres.push(Fibre {
            depth,
            to: None,
            points: vec![from],
            widths: vec![width],
            along: Vec::new(),
            branches: Vec::new(),
            heat: 0.,
        });
        self.neurons[owner].dendrites.push(index);
        let (mut point, mut angle, mut curl) = (from, angle, 0_f32);
        for i in 1..=count {
            curl = (curl + (rng.unit() - 0.5) * 0.16) * 0.85;
            angle += curl;
            point = [point[0] + angle.cos() * step, point[1] + angle.sin() * step];
            let share = i as f32 / count as f32;
            let run = i as f32 * step;
            // Wide at the body, flaring into the stem.
            let flare = if generation == 0 {
                0.22 + 0.78 * (-run / (radius * 0.9)).exp()
            } else {
                1.
            };
            let here = (width * flare * (1. - 0.75 * share)).max(thinnest);
            self.fibres[index].points.push(point);
            self.fibres[index].widths.push(here);
            if generation < depth + 1 && share > 0.2 && share < 0.8 && rng.unit() < 0.13 {
                let side = if rng.unit() < 0.5 { -1. } else { 1. };
                let branch = self.grow(
                    Branch {
                        owner,
                        from: point,
                        angle: angle + side * (0.45 + rng.unit() * 0.6),
                        width: here * 0.8,
                        length: (length - run) * (0.55 + rng.unit() * 0.4),
                        generation: generation + 1,
                    },
                    rng,
                );
                self.fibres[index].branches.push((run, branch));
            }
        }
        measure(&mut self.fibres[index]);
        index
    }

    /// Each cell's axons: a thin, winding fibre to one or two of the nearest
    /// cells at its depth.
    pub(super) fn grow_axons(&mut self) {
        for from in 0..self.neurons.len() {
            let (depth, centre, radius) = {
                let n = &self.neurons[from];
                (n.depth, n.at, n.radius)
            };
            let mut rng = Rng::new(self.neurons[from].seed ^ 0xA705_A705);
            let mut near: Vec<(f32, usize)> = self
                .neurons
                .iter()
                .enumerate()
                .filter(|(to, n)| *to != from && n.depth == depth)
                .map(|(to, n)| ((n.at[0] - centre[0]).hypot(n.at[1] - centre[1]), to))
                .collect();
            near.sort_by(|first, second| first.0.total_cmp(&second.0));
            let count = (1 + usize::from(rng.unit() < 0.5)).min(near.len());
            let axon = DEPTHS[depth].axon;
            for &(distance, to) in &near[..count] {
                let other = &self.neurons[to];
                if distance < radius + other.radius + 12. {
                    continue;
                }
                let unit = [
                    (other.at[0] - centre[0]) / distance,
                    (other.at[1] - centre[1]) / distance,
                ];
                let steps = ((distance / 12.).round() as usize).max(6);
                let bend =
                    distance * (0.07 + rng.unit() * 0.11) * if rng.unit() < 0.5 { -1. } else { 1. };
                let (phase, waves) = (rng.unit() * std::f32::consts::TAU, 1.5 + rng.unit() * 2.);
                // It stops at the other cell's membrane.
                let end = 1. - other.radius * 0.85 / distance;
                let mut fibre = Fibre {
                    depth,
                    to: Some(to),
                    points: Vec::with_capacity(steps + 1),
                    widths: Vec::with_capacity(steps + 1),
                    along: Vec::new(),
                    branches: Vec::new(),
                    heat: 0.,
                };
                for i in 0..=steps {
                    let share = end * i as f32 / steps as f32;
                    let off = (std::f32::consts::PI * share).sin()
                        * bend
                        * (1. + 0.5 * (share * waves * std::f32::consts::PI + phase).sin());
                    fibre.points.push([
                        centre[0] + unit[0] * distance * share - unit[1] * off,
                        centre[1] + unit[1] * distance * share + unit[0] * off,
                    ]);
                    // Wide where it leaves the body, the axon hillock.
                    fibre.widths.push(
                        axon + (radius * 0.55 - axon).max(0.)
                            * (-distance * share / (radius * 0.8)).exp(),
                    );
                }
                measure(&mut fibre);
                self.neurons[from].axons.push(self.fibres.len());
                self.fibres.push(fibre);
            }
        }
    }
}
