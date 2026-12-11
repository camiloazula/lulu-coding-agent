//! The neurons behind an empty session (`app.md` §9.16): a field of nerve
//! cells at three depths, each a body with tapering, forking dendrites and
//! one or two long axons to a neighbour, drawn as a ghost under the room.
//! Now and then one fires: its body lights, a signal runs down its axons to
//! the next cell, which may fire in turn, and out along its dendrites to a
//! flash at their tips. The pointer wakes the cell it passes and each key
//! typed in the composer sends a signal up from below.
//!
//! This is the field itself, and pure: where every cell and fibre is, what is
//! lit, and how a signal moves on in a step of time. `views::neurons` paints
//! it and drives it. The same size gives the same field on every run, and a
//! far or middle cell's place and shape come from its own cell of the grid,
//! so a window that grows keeps those cells (the five near ones sit at shares
//! of the size).

/// One depth of the field: the far cells are small, faint and slow, the near
/// ones large, with a membrane, and quick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Depth {
    /// How strong the depth is drawn, before [`PRESENCE`].
    pub alpha: f32,
    /// The tint's share of the membrane's colour.
    pub rim: f32,
    /// The tint's share inside the membrane; a depth with no [`Self::edge`]
    /// is drawn flat in its rim colour.
    pub body: f32,
    /// How thick the membrane is, in px.
    pub edge: f32,
    /// How far the depth drifts from its place, in px.
    pub drift: f32,
    /// How fast a signal runs, in px a second.
    pub speed: f32,
    /// How strong its light is, before [`GLOW`].
    pub glow: f32,
    /// How wide a lit fibre is drawn.
    pub line: f32,
    /// How far a signal's light reaches.
    pub halo: f32,
    /// How large a signal's bright head is.
    pub bead: f32,
    /// How thin a dendrite gets.
    pub thinnest: f32,
    /// How wide an axon is.
    pub axon: f32,
    /// How far apart the points of a fibre are at least, in px: the far
    /// cells, small and faint, are drawn with fewer.
    pub step: f32,
    /// How many points round the end of a fibre.
    pub cap: usize,
}

/// The three depths, far to near.
pub const DEPTHS: [Depth; 3] = [
    Depth {
        alpha: 0.45,
        rim: 0.28,
        body: 0.,
        edge: 0.,
        drift: 4.,
        speed: 90.,
        glow: 0.4,
        line: 1.2,
        halo: 7.,
        bead: 1.2,
        thinnest: 1.4,
        axon: 1.3,
        step: 7.,
        cap: 0,
    },
    Depth {
        alpha: 0.5,
        rim: 0.34,
        body: 0.1,
        edge: 1.,
        drift: 9.,
        speed: 170.,
        glow: 0.6,
        line: 1.4,
        halo: 11.,
        bead: 1.6,
        thinnest: 0.9,
        axon: 1.5,
        step: 6.,
        cap: 1,
    },
    Depth {
        alpha: 0.55,
        rim: 0.44,
        body: 0.12,
        edge: 1.4,
        drift: 15.,
        speed: 260.,
        glow: 0.75,
        line: 2.,
        halo: 18.,
        bead: 2.4,
        thinnest: 1.3,
        axon: 2.6,
        step: 3.,
        cap: 3,
    },
];

/// How many cells there are: the grid's cells are this many times smaller in
/// area than at 1.
pub const DENSITY: f32 = 2.;

/// How strong the resting cells are drawn: a ghost under the room.
pub const PRESENCE: f32 = 0.4;

/// How strong the light of a signal is.
pub const GLOW: f32 = 0.7;

/// How fast the field's time runs against the clock's.
pub const SPEED: f32 = 0.6;

/// How long a cell that fired rests before it can fire again, in the field's
/// seconds.
const REST: f32 = 1.6;

/// The weakest signal that still makes a cell fire.
const THRESHOLD: f32 = 0.24;

/// The most signals on their way at once.
const BUSY: usize = 140;

/// How near the pointer passes a cell to wake it, in px from its body.
pub const REACH: f32 = 80.;

/// The near cells: where each sits, as shares of the field's width and
/// height, and its radius in px. Placed by hand, off the middle where the
/// starters are.
const NEAR: [(f32, f32, f32); 5] = [
    (0.09, 0.2, 25.),
    (0.89, 0.17, 29.),
    (0.77, 0.72, 21.),
    (0.17, 0.7, 23.),
    (0.52, 0.04, 19.),
];

/// A small, fast generator of numbers: the same seed gives the same field.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    /// A generator from `seed`.
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// A generator for a cell of the grid: its depth, column and row.
    fn cell(depth: usize, column: i64, row: i64) -> Self {
        let mut seed = 0x2026_1203_u64;
        for part in [depth as u64, column as u64, row as u64] {
            seed = (seed ^ part).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            seed ^= seed >> 29;
        }
        Self(seed)
    }

    /// A number in `0..1`.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn unit(&mut self) -> f32 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 40) as f32 / (1_u64 << 24) as f32
    }

    /// A number in `0..n`.
    fn below(&mut self, n: usize) -> usize {
        ((self.unit() * n as f32) as usize).min(n.saturating_sub(1))
    }
}

/// A point in the field, in px from its top left corner.
pub type At = [f32; 2];

/// One nerve cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Neuron {
    /// Its depth, an index of [`DEPTHS`].
    pub depth: usize,
    /// Where its body is.
    pub at: At,
    /// How large its body is.
    pub radius: f32,
    /// Which way its body leans, in radians.
    pub turn: f32,
    /// Where its nucleus sits in it, as shares of its radius.
    pub nucleus: At,
    /// The numbers its fibres are grown from: its own cell of the grid's,
    /// so the same cell grows the same fibres in a field of any size.
    pub seed: u64,
    /// Its dendrites, as indexes of [`Field::fibres`]: those that leave the
    /// body.
    pub roots: Vec<usize>,
    /// Its dendrites and their branches.
    pub dendrites: Vec<usize>,
    /// Its axons.
    pub axons: Vec<usize>,
    /// How lit it is, from 0 (at rest) to 1.
    pub lit: f32,
    /// How long until it can fire again.
    pub rest: f32,
}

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
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
        let (a, b) = (self.points[at - 1], self.points[at]);
        [a[0] + (b[0] - a[0]) * share, a[1] + (b[1] - a[1]) * share]
    }

    /// Its outline, as a closed polygon, `inset` in from its edge on every
    /// side: the side to the left of its way out, a round cap at its end, the
    /// other side back, and a round cap at its start. Every outline turns the
    /// same way, so overlapping outlines fill as one. Where it is thinner
    /// than twice the inset it stops; one with nothing left is empty.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
            let a = points[at.saturating_sub(1)];
            let b = points[(at + 1).min(count - 1)];
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let norm = dx.hypot(dy).max(1e-4);
            [-dy / norm, dx / norm]
        };
        let mut outline = Vec::with_capacity(count * 2 + 8);
        for (at, point) in points.iter().enumerate() {
            let n = normal(at);
            outline.push([point[0] + n[0] * half[at], point[1] + n[1] * half[at]]);
        }
        let round = DEPTHS[self.depth].cap;
        cap(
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
        cap(&mut outline, points[0], [-n[0], -n[1]], half[0], round);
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
        ribbon(&self.outline(inset), DEPTHS[self.depth].cap)
    }
}

/// An outline made by [`Fibre::outline`], `cap` points round each end, as
/// triangles.
fn ribbon(outline: &[At], cap: usize) -> Vec<[At; 3]> {
    if outline.len() < 4 + 2 * cap {
        return Vec::new();
    }
    let n = (outline.len() - 2 * cap) / 2;
    let left = |i: usize| outline[i];
    let right = |i: usize| outline[n + cap + (n - 1 - i)];
    let mut triangles = Vec::with_capacity(outline.len());
    for i in 0..n - 1 {
        triangles.push([left(i), right(i), left(i + 1)]);
        triangles.push([right(i), right(i + 1), left(i + 1)]);
    }
    let end: Vec<At> = std::iter::once(left(n - 1))
        .chain(outline[n..n + cap].iter().copied())
        .chain(std::iter::once(right(n - 1)))
        .collect();
    let start: Vec<At> = std::iter::once(right(0))
        .chain(outline[2 * n + cap..].iter().copied())
        .chain(std::iter::once(left(0)))
        .collect();
    fan(&mut triangles, &end);
    fan(&mut triangles, &start);
    triangles
}

/// A convex polygon as triangles from its first point.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn fan(triangles: &mut Vec<[At; 3]>, polygon: &[At]) {
    for k in 1..polygon.len().saturating_sub(1) {
        triangles.push([polygon[0], polygon[k], polygon[k + 1]]);
    }
}

/// A half circle round `point` from its `normal` side to the other, leaving
/// the way `normal` turns to, as `points` points without its two ends.
fn cap(outline: &mut Vec<At>, point: At, normal: At, half: f32, points: usize) {
    let steps = points + 1;
    // The way on is the normal turned a quarter clockwise.
    let ahead = [normal[1], -normal[0]];
    for step in 1..steps {
        let angle = std::f32::consts::PI * step as f32 / steps as f32;
        let (sin, cos) = angle.sin_cos();
        outline.push([
            point[0] + (normal[0] * cos + ahead[0] * sin) * half,
            point[1] + (normal[1] * cos + ahead[1] * sin) * half,
        ]);
    }
}

/// A signal on its way along a fibre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pulse {
    /// The fibre, an index of [`Field::fibres`].
    pub fibre: usize,
    /// How far along it the signal is.
    pub at: f32,
    /// How strong it is, from 0 to 1.
    pub strength: f32,
    /// How fast it runs, in px a second.
    pub speed: f32,
}

/// The flash where a signal reached the end of a dendrite.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spark {
    /// Where.
    pub at: At,
    /// Its depth.
    pub depth: usize,
    /// How bright it still is.
    pub strength: f32,
}

/// The whole field.
#[derive(Debug, Clone)]
pub struct Field {
    /// How wide it is, in px.
    pub width: f32,
    /// How tall it is, in px.
    pub height: f32,
    /// Its cells.
    pub neurons: Vec<Neuron>,
    /// Their fibres.
    pub fibres: Vec<Fibre>,
    /// The signals on their way.
    pub pulses: Vec<Pulse>,
    /// The flashes at the ends of dendrites.
    pub sparks: Vec<Spark>,
    /// The signals that start in this step, after the ones on their way.
    spawn: Vec<Pulse>,
    /// The field's time, in its seconds.
    pub clock: f32,
    /// How long until a cell fires on its own.
    next: f32,
    /// The numbers the field draws while it runs.
    rng: Rng,
}

impl Field {
    /// The field for an area `width` by `height` px.
    #[must_use]
    pub fn new(width: f32, height: f32) -> Self {
        let mut neurons = Vec::new();
        scatter(
            &mut neurons,
            0,
            150. / DENSITY.sqrt(),
            0.22,
            (2.6, 2.2),
            width,
            height,
        );
        scatter(
            &mut neurons,
            1,
            300. / DENSITY.sqrt(),
            0.15,
            (7., 4.5),
            width,
            height,
        );
        for (at, (x, y, radius)) in NEAR.iter().enumerate() {
            let mut rng = Rng::cell(2, at as i64, 0);
            let jitter = [(rng.unit() - 0.5) * 50., (rng.unit() - 0.5) * 50.];
            let radius = radius * (0.9 + rng.unit() * 0.2);
            neurons.push(neuron(
                2,
                [x * width + jitter[0], y * height + jitter[1]],
                radius,
                rng,
            ));
        }
        let mut field = Self {
            width,
            height,
            neurons,
            fibres: Vec::new(),
            pulses: Vec::new(),
            sparks: Vec::new(),
            spawn: Vec::new(),
            clock: 0.,
            next: 0.4,
            rng: Rng::new(0x5EED),
        };
        field.grow_dendrites();
        field.grow_axons();
        field
    }

    /// Each cell's dendrites: wide where they leave the body, then wandering,
    /// thinning and forking.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn grow_dendrites(&mut self) {
        for at in 0..self.neurons.len() {
            let (depth, centre, radius, turn) = {
                let n = &self.neurons[at];
                (n.depth, n.at, n.radius, n.turn)
            };
            let mut rng = Rng::new(self.neurons[at].seed ^ 0xD3D7_17E5);
            let count = 3 + depth + rng.below(3);
            for k in 0..count {
                let angle = turn
                    + (k as f32 + (rng.unit() - 0.5) * 0.6) * std::f32::consts::TAU / count as f32;
                let length = radius
                    * if depth == 2 {
                        5. + rng.unit() * 4.5
                    } else {
                        6. + rng.unit() * 6.
                    };
                let root = self.grow(at, centre, angle, radius * 1.15, length, 0, &mut rng);
                self.neurons[at].roots.push(root);
            }
        }
    }

    /// One dendrite of cell `owner`, and its branches: their indexes go on
    /// the cell's list, and the dendrite's is returned.
    #[expect(clippy::too_many_arguments, reason = "the parts of one branch")]
    fn grow(
        &mut self,
        owner: usize,
        from: At,
        angle: f32,
        width: f32,
        length: f32,
        generation: usize,
        rng: &mut Rng,
    ) -> usize {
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
                    owner,
                    point,
                    angle + side * (0.45 + rng.unit() * 0.6),
                    here * 0.8,
                    (length - run) * (0.55 + rng.unit() * 0.4),
                    generation + 1,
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
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn grow_axons(&mut self) {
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
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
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

    /// Cell `at` lights. If it is rested and the signal is strong enough, it
    /// fires: signals leave down its axons and out along its dendrites.
    /// `relayed` is a signal that came down another cell's axon, which
    /// spreads less than one that started here.
    pub fn fire(&mut self, at: usize, strength: f32, relayed: bool) {
        let Some(n) = self.neurons.get_mut(at) else {
            return;
        };
        n.lit = n.lit.max(strength);
        if n.rest > 0. || strength < THRESHOLD {
            return;
        }
        n.rest = REST;
        let (depth, radius) = (n.depth, n.radius);
        let (axons, roots) = (n.axons.clone(), n.roots.clone());
        let speed = DEPTHS[depth].speed;
        for fibre in axons {
            if self.rng.unit() > if relayed { 0.75 } else { 0.97 } || self.busy() {
                continue;
            }
            let speed = speed * (0.8 + self.rng.unit() * 0.4);
            self.spawn.push(Pulse {
                fibre,
                at: radius * 0.5,
                strength: strength * if relayed { 0.78 } else { 0.92 },
                speed,
            });
        }
        for fibre in roots {
            if self.rng.unit() > 0.6 || self.busy() {
                continue;
            }
            let speed = speed * (0.6 + self.rng.unit() * 0.3);
            self.spawn.push(Pulse {
                fibre,
                at: radius * 0.6,
                strength: strength * 0.62,
                speed,
            });
        }
    }

    fn busy(&self) -> bool {
        self.pulses.len() + self.spawn.len() >= BUSY
    }

    /// The cell whose body is nearest `point`, if one is within `reach` of it.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn nearest(&self, point: At, reach: f32) -> Option<usize> {
        self.neurons
            .iter()
            .enumerate()
            .map(|(at, n)| {
                (
                    at,
                    (n.at[0] - point[0]).hypot(n.at[1] - point[1]) - n.radius,
                )
            })
            .filter(|(_, gap)| *gap < reach)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(at, _)| at)
    }

    /// The pointer passed `point`: the nearest rested cell within [`REACH`]
    /// fires. Whether one did.
    pub fn poke(&mut self, point: At) -> bool {
        match self.nearest(point, REACH) {
            Some(at) if self.neurons[at].rest <= 0. => {
                self.fire(at, 0.85, false);
                true
            }
            _ => false,
        }
    }

    /// A key was typed in the composer, whose middle is `middle` and which
    /// reaches `half` either side of it: a cell a little way past one side or
    /// the other, at its height, fires, so the light stays out of the middle
    /// where the words are.
    pub fn typed(&mut self, middle: At, half: f32) {
        let side = if self.rng.unit() < 0.5 { -1. } else { 1. };
        let x = middle[0] + side * (half + 24. + self.rng.unit() * 120.);
        let y = middle[1] + (self.rng.unit() - 0.5) * 80.;
        if let Some(at) = self.nearest([x.clamp(0., self.width), y], 260.) {
            self.fire(at, 0.9, false);
        }
    }

    /// Light every sixth cell and its dendrites, for a field that does not
    /// move: what a held clock or less motion shows.
    pub fn still(&mut self) {
        for at in (0..self.neurons.len()).step_by(6) {
            self.neurons[at].lit = 0.8;
            for &fibre in &self.neurons[at].dendrites {
                self.fibres[fibre].heat = 0.6;
            }
        }
    }

    /// Take on `old`'s time: a field built again for a new size goes on
    /// from where the old one was, so its drift does not jump.
    pub fn carry(&mut self, old: &Self) {
        self.clock = old.clock;
        self.next = old.next;
        self.rng = old.rng.clone();
    }

    /// How far depth `depth` has drifted from its place now.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn drift(&self, depth: usize) -> At {
        let reach = DEPTHS[depth].drift;
        let d = depth as f32;
        [
            (self.clock * 0.07 + d * 2.1).sin() * reach,
            (self.clock * 0.055 + d * 1.3).cos() * reach,
        ]
    }

    /// Move the field on by `dt` of its seconds: a cell fires on its own now
    /// and then, the signals run on, those that reach a cell make it fire and
    /// those at the end of a dendrite flash, and every light fades.
    pub fn step(&mut self, dt: f32) {
        self.clock += dt;
        self.next -= dt;
        if self.next <= 0. && !self.neurons.is_empty() {
            let at = self.rng.below(self.neurons.len());
            self.fire(at, 1., false);
            self.next = 0.5 + self.rng.unit() * 1.1;
        }
        let mut on = Vec::with_capacity(self.pulses.len());
        for mut pulse in std::mem::take(&mut self.pulses) {
            let was = pulse.at;
            pulse.at += dt * pulse.speed;
            let fibre = &mut self.fibres[pulse.fibre];
            let length = fibre.length();
            fibre.heat = fibre
                .heat
                .max(pulse.strength * (pulse.at / length.max(1.)).min(1.));
            for &(at, branch) in &fibre.branches {
                if at > was
                    && at <= pulse.at
                    && pulse.strength > 0.15
                    && on.len() + self.spawn.len() < BUSY
                {
                    self.spawn.push(Pulse {
                        fibre: branch,
                        at: 0.,
                        strength: pulse.strength * 0.85,
                        speed: pulse.speed,
                    });
                }
            }
            if pulse.at < length {
                on.push(pulse);
                continue;
            }
            let (to, end, depth) = (
                fibre.to,
                fibre.points.last().copied().unwrap_or_default(),
                fibre.depth,
            );
            match to {
                Some(to) => self.fire(to, pulse.strength, true),
                None => self.sparks.push(Spark {
                    at: end,
                    depth,
                    strength: pulse.strength,
                }),
            }
        }
        on.append(&mut self.spawn);
        self.pulses = on;
        let (cells, fibres, sparks) = ((-dt * 1.4).exp(), (-dt * 1.8).exp(), (-dt * 2.6).exp());
        for n in &mut self.neurons {
            n.lit *= cells;
            n.rest -= dt;
        }
        for fibre in &mut self.fibres {
            fibre.heat *= fibres;
        }
        for spark in &mut self.sparks {
            spark.strength *= sparks;
        }
        self.sparks.retain(|spark| spark.strength > 0.03);
    }
}

/// The cells of one depth, one to a cell of a grid `size` px square, some
/// cells left empty: each from its own cell's numbers, so a larger field has
/// the same cells where it had them.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
fn scatter(
    neurons: &mut Vec<Neuron>,
    depth: usize,
    size: f32,
    empty: f32,
    (smallest, spread): (f32, f32),
    width: f32,
    height: f32,
) {
    let columns = (width / size).ceil() as i64 + 1;
    let rows = (height / size).ceil() as i64 + 1;
    for row in 0..rows {
        for column in 0..columns {
            let mut rng = Rng::cell(depth, column, row);
            if rng.unit() < empty {
                continue;
            }
            let at = [
                (column as f32 + rng.unit()) * size - size * 0.3,
                (row as f32 + rng.unit()) * size - size * 0.3,
            ];
            let radius = smallest + rng.unit() * spread;
            neurons.push(neuron(depth, at, radius, rng));
        }
    }
}

/// A cell with no fibres yet.
fn neuron(depth: usize, at: At, radius: f32, mut rng: Rng) -> Neuron {
    let turn = rng.unit() * std::f32::consts::TAU;
    let nucleus = [rng.unit() - 0.5, rng.unit() - 0.5];
    Neuron {
        depth,
        at,
        radius,
        turn,
        nucleus,
        seed: rng.0,
        roots: Vec::new(),
        dendrites: Vec::new(),
        axons: Vec::new(),
        lit: 0.,
        rest: 0.,
    }
}

/// How far along `fibre` each of its points is.
fn measure(fibre: &mut Fibre) {
    let mut total = 0.;
    fibre.along = Vec::with_capacity(fibre.points.len());
    fibre.along.push(0.);
    for pair in fibre.points.windows(2) {
        total += (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]);
        fibre.along.push(total);
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    fn field() -> Field {
        Field::new(1180., 866.)
    }

    #[test]
    fn the_same_size_gives_the_same_field() {
        let (a, b) = (field(), field());
        assert_eq!(a.neurons, b.neurons);
        assert_eq!(a.fibres, b.fibres);
    }

    #[test]
    fn there_are_three_depths_with_five_near_cells() {
        let f = field();
        let at = |depth| f.neurons.iter().filter(|n| n.depth == depth).count();
        assert!(at(0) > 2 * at(1), "far {} mid {}", at(0), at(1));
        assert!(at(1) > 10, "mid {}", at(1));
        assert_eq!(at(2), NEAR.len());
        // The near cells are the largest.
        let largest_far = f
            .neurons
            .iter()
            .filter(|n| n.depth == 0)
            .map(|n| n.radius)
            .fold(0., f32::max);
        let smallest_near = f
            .neurons
            .iter()
            .filter(|n| n.depth == 2)
            .map(|n| n.radius)
            .fold(f32::MAX, f32::min);
        assert!(largest_far < smallest_near);
    }

    #[test]
    fn a_wider_window_keeps_the_cells_it_had() {
        let small = Field::new(800., 600.);
        let large = Field::new(1600., 600.);
        // The far and middle cells come from their own cells of the grid: the
        // same place, the same lean and the same dendrites.
        let same = |a: At, b: At| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3);
        for n in small.neurons.iter().filter(|n| n.depth < 2) {
            let m = large
                .neurons
                .iter()
                .find(|m| m.depth == n.depth && same(m.at, n.at))
                .unwrap_or_else(|| panic!("{:?} moved", n.at));
            assert!((m.turn - n.turn).abs() < 1e-6);
            assert_eq!(m.roots.len(), n.roots.len());
            for (a, b) in n.roots.iter().zip(&m.roots) {
                let (a, b) = (&small.fibres[*a], &large.fibres[*b]);
                assert_eq!(a.points.len(), b.points.len());
                assert!(a.points.iter().zip(&b.points).all(|(p, q)| same(*p, *q)));
            }
        }
    }

    #[test]
    fn a_field_built_again_goes_on_from_the_old_ones_time() {
        let mut old = field();
        old.step(30.);
        let mut new = Field::new(1300., 900.);
        new.carry(&old);
        assert!((new.clock - old.clock).abs() < 1e-6);
        assert_eq!(new.drift(2), old.drift(2));
    }

    #[test]
    fn every_cell_has_dendrites_that_thin_out_and_axons_reach_a_cell_of_its_depth() {
        let f = field();
        for n in &f.neurons {
            assert!(n.roots.len() >= 3 + n.depth, "{} roots", n.roots.len());
            for &root in &n.roots {
                let d = &f.fibres[root];
                assert!(!d.is_axon());
                assert!(d.widths[0] > *d.widths.last().unwrap());
                assert!(d
                    .widths
                    .iter()
                    .all(|w| *w >= DEPTHS[n.depth].thinnest - 1e-4));
                assert_eq!(d.points.len(), d.widths.len());
                assert_eq!(d.points.len(), d.along.len());
            }
            for &axon in &n.axons {
                let a = &f.fibres[axon];
                let to = a.to.unwrap();
                assert_eq!(f.neurons[to].depth, n.depth);
                assert!(a.length() > n.radius);
            }
        }
        assert!(f.neurons.iter().map(|n| n.axons.len()).sum::<usize>() > f.neurons.len() / 2);
        assert!(
            f.fibres.iter().any(|fibre| !fibre.branches.is_empty()),
            "some dendrites fork"
        );
    }

    #[test]
    fn an_outline_goes_round_the_fibre_and_stops_where_it_is_too_thin() {
        let fibre = Fibre {
            depth: 2,
            to: None,
            points: vec![[0., 0.], [10., 0.], [20., 0.], [30., 0.]],
            widths: vec![8., 6., 4., 2.],
            along: vec![0., 10., 20., 30.],
            branches: Vec::new(),
            heat: 0.,
        };
        let outline = fibre.outline(0.);
        // Four points a side and three on each cap.
        assert_eq!(outline.len(), 4 * 2 + 3 * 2);
        // The first side is the left of the way out (y up the screen is
        // negative), the end cap passes beyond the last point.
        assert_eq!(outline[0], [0., 4.]);
        assert!(outline[4..7].iter().any(|p| p[0] > 30.5));
        assert_eq!(outline[7], [30., -1.]);
        // Inset by 1.5 the last point is too thin and is left out.
        assert_eq!(fibre.outline(1.5).len(), 3 * 2 + 3 * 2);
        assert!(fibre.outline(3.5).is_empty());

        // As triangles it covers the outline's area: a strip of two a
        // segment, and a fan of three over each cap of three points (five with
        // its two ends).
        let triangles = fibre.triangles(0.);
        assert_eq!(triangles.len(), 3 * 2 + 3 * 2);
        let area = |p: &[At]| {
            p.iter()
                .zip(p.iter().cycle().skip(1))
                .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
                .sum::<f32>()
                .abs()
                / 2.
        };
        let covered: f32 = triangles.iter().map(|t| area(t)).sum();
        assert!(
            (covered - area(&fibre.outline(0.))).abs() < 0.01,
            "{covered}"
        );
        assert!(fibre.triangles(3.5).is_empty());
    }

    #[test]
    fn a_point_along_a_fibre_is_between_its_points() {
        let f = field();
        let fibre = f.fibres.iter().find(|fibre| fibre.is_axon()).unwrap();
        assert_eq!(fibre.point_at(0.), fibre.points[0]);
        assert_eq!(
            fibre.point_at(fibre.length() + 5.),
            *fibre.points.last().unwrap()
        );
        let half = fibre.point_at(fibre.length() / 2.);
        let near = fibre
            .points
            .iter()
            .map(|p| (p[0] - half[0]).hypot(p[1] - half[1]))
            .fold(f32::MAX, f32::min);
        assert!(near < 13., "{near}");
    }

    #[test]
    fn a_cell_that_fires_sends_signals_down_its_axons_and_rests() {
        let mut f = field();
        let at = f.neurons.iter().position(|n| !n.axons.is_empty()).unwrap();
        f.fire(at, 1., false);
        assert!((f.neurons[at].lit - 1.).abs() < 1e-6);
        assert!(f.neurons[at].rest > 0.);
        f.step(0.001);
        assert!(!f.pulses.is_empty());
        let count = f.pulses.len();
        // Resting, it lights again but sends nothing.
        f.fire(at, 1., false);
        f.step(0.001);
        assert!(f.pulses.len() <= count + 1, "only a cell firing on its own");
    }

    #[test]
    fn a_weak_signal_lights_a_cell_without_firing_it() {
        let mut f = field();
        f.fire(3, THRESHOLD / 2., false);
        assert!(f.neurons[3].lit > 0.);
        assert!(f.neurons[3].rest <= 0.);
    }

    #[test]
    fn a_signal_down_an_axon_reaches_the_next_cell_and_lights_it() {
        let mut f = field();
        let (from, axon) = f
            .neurons
            .iter()
            .enumerate()
            .find_map(|(at, n)| n.axons.first().map(|&axon| (at, axon)))
            .unwrap();
        let to = f.fibres[axon].to.unwrap();
        // No cell fires on its own in this test.
        f.next = f32::MAX;
        f.pulses.push(Pulse {
            fibre: axon,
            at: 0.,
            strength: 1.,
            speed: f.fibres[axon].length() * 10.,
        });
        assert!(f.neurons[to].lit < 1e-6 || from == to);
        f.step(0.11);
        assert!(f.neurons[to].lit > 0.5, "{}", f.neurons[to].lit);
        assert!(f.fibres[axon].heat > 0.5);
    }

    #[test]
    fn a_signal_at_the_end_of_a_dendrite_flashes_and_fades() {
        let mut f = field();
        f.next = f32::MAX;
        let root = f.neurons[0].roots[0];
        f.pulses.push(Pulse {
            fibre: root,
            at: 0.,
            strength: 1.,
            speed: f.fibres[root].length() * 10.,
        });
        f.step(0.11);
        assert_eq!(f.sparks.len(), 1);
        for _ in 0..200 {
            f.step(0.05);
        }
        assert!(f.sparks.is_empty());
        assert!(f.fibres[root].heat < 0.01);
    }

    #[test]
    fn signals_are_capped() {
        let mut f = field();
        f.next = f32::MAX;
        for at in 0..f.neurons.len() {
            f.fire(at, 1., false);
        }
        f.step(0.001);
        assert!(f.pulses.len() <= BUSY);
    }

    #[test]
    fn the_pointer_wakes_the_cell_it_passes_and_only_one_near_it() {
        let mut f = field();
        let at = f.neurons[10].at;
        let woken = f.nearest(at, REACH).unwrap();
        assert!(f.poke(at));
        assert!(f.neurons[woken].lit > 0.8);
        assert!(!f.poke(at), "it rests");
        assert!(!f.poke([-5_000., -5_000.]), "nothing is near");
    }

    #[test]
    fn a_key_typed_lights_a_cell_near_a_side_of_the_composer() {
        let mut f = field();
        let (middle, half) = ([f.width / 2., f.height / 2. - 48.], 380.);
        f.typed(middle, half);
        let lit: Vec<&Neuron> = f.neurons.iter().filter(|n| n.lit > 0.).collect();
        assert_eq!(lit.len(), 1);
        // Within reach of the height of the composer, never far above or below.
        assert!(
            (lit[0].at[1] - middle[1]).abs() < 260. + 40. + lit[0].radius,
            "{:?}",
            lit[0].at
        );
        // Many keys: both sides are used.
        let mut g = field();
        for _ in 0..60 {
            g.typed(middle, half);
        }
        let left = g
            .neurons
            .iter()
            .any(|n| n.lit > 0. && n.at[0] < middle[0] - 100.);
        let right = g
            .neurons
            .iter()
            .any(|n| n.lit > 0. && n.at[0] > middle[0] + 100.);
        assert!(left && right, "both sides of the composer light up");
    }

    #[test]
    fn a_still_field_has_every_sixth_cell_lit() {
        let mut f = field();
        f.still();
        let lit = f.neurons.iter().filter(|n| n.lit > 0.).count();
        assert_eq!(lit, f.neurons.len().div_ceil(6));
    }

    #[test]
    fn the_depths_drift_by_their_own_amounts() {
        let mut f = field();
        f.step(10.);
        for (depth, d) in DEPTHS.iter().enumerate() {
            let [x, y] = f.drift(depth);
            assert!(x.abs() <= d.drift && y.abs() <= d.drift);
        }
        assert!(f.drift(2)[0].abs() > 0. || f.drift(2)[1].abs() > 0.);
    }

    #[test]
    fn left_alone_cells_fire_on_their_own() {
        let mut f = field();
        for _ in 0..60 {
            f.step(1. / 30.);
        }
        assert!(f.neurons.iter().any(|n| n.lit > 0.));
    }
}
