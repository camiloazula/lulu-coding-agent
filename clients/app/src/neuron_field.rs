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

mod fibre;

use self::fibre::Branch;
pub use self::fibre::Fibre;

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
    pub end_points: usize,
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
        end_points: 0,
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
        end_points: 1,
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
        end_points: 3,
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
    pub fn unit(&mut self) -> f32 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^= mixed >> 31;
        (mixed >> 40) as f32 / (1_u64 << 24) as f32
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
    /// Its dendrites, as indexes of [`NeuronField::fibres`]: those that leave the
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

/// An outline made by [`Fibre::outline`], `end_points` points round each end, as
/// triangles.
fn ribbon(outline: &[At], end_points: usize) -> Vec<[At; 3]> {
    if outline.len() < 4 + 2 * end_points {
        return Vec::new();
    }
    let n = (outline.len() - 2 * end_points) / 2;
    let left = |i: usize| outline[i];
    let right = |i: usize| outline[n + end_points + (n - 1 - i)];
    let mut triangles = Vec::with_capacity(outline.len());
    for i in 0..n - 1 {
        triangles.push([left(i), right(i), left(i + 1)]);
        triangles.push([right(i), right(i + 1), left(i + 1)]);
    }
    let end: Vec<At> = std::iter::once(left(n - 1))
        .chain(outline[n..n + end_points].iter().copied())
        .chain(std::iter::once(right(n - 1)))
        .collect();
    let start: Vec<At> = std::iter::once(right(0))
        .chain(outline[2 * n + end_points..].iter().copied())
        .chain(std::iter::once(left(0)))
        .collect();
    fan(&mut triangles, &end);
    fan(&mut triangles, &start);
    triangles
}

/// A convex polygon as triangles from its first point.
pub fn fan(triangles: &mut Vec<[At; 3]>, polygon: &[At]) {
    for corner in 1..polygon.len().saturating_sub(1) {
        triangles.push([polygon[0], polygon[corner], polygon[corner + 1]]);
    }
}

/// A half circle round `point` from its `normal` side to the other, leaving
/// the way `normal` turns to, as `points` points without its two ends.
fn half_circle(outline: &mut Vec<At>, point: At, normal: At, half: f32, points: usize) {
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
    /// The fibre, an index of [`NeuronField::fibres`].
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
pub struct NeuronField {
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

impl NeuronField {
    /// The field for an area `width` by `height` px.
    #[must_use]
    pub fn new(width: f32, height: f32) -> Self {
        let mut neurons = Vec::new();
        scatter(
            &mut neurons,
            Scatter {
                depth: 0,
                size: 150. / DENSITY.sqrt(),
                empty: 0.22,
                smallest: 2.6,
                spread: 2.2,
                width,
                height,
            },
        );
        scatter(
            &mut neurons,
            Scatter {
                depth: 1,
                size: 300. / DENSITY.sqrt(),
                empty: 0.15,
                smallest: 7.,
                spread: 4.5,
                width,
                height,
            },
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
    fn grow_dendrites(&mut self) {
        for at in 0..self.neurons.len() {
            let (depth, centre, radius, turn) = {
                let n = &self.neurons[at];
                (n.depth, n.at, n.radius, n.turn)
            };
            let mut rng = Rng::new(self.neurons[at].seed ^ 0xD3D7_17E5);
            let count = 3 + depth + rng.below(3);
            for branch in 0..count {
                let angle = turn
                    + (branch as f32 + (rng.unit() - 0.5) * 0.6) * std::f32::consts::TAU
                        / count as f32;
                let length = radius
                    * if depth == 2 {
                        5. + rng.unit() * 4.5
                    } else {
                        6. + rng.unit() * 6.
                    };
                let root = self.grow(
                    Branch {
                        owner: at,
                        from: centre,
                        angle,
                        width: radius * 1.15,
                        length,
                        generation: 0,
                    },
                    &mut rng,
                );
                self.neurons[at].roots.push(root);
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
            .min_by(|first, second| first.1.total_cmp(&second.1))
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
    pub fn drift(&self, depth: usize) -> At {
        let reach = DEPTHS[depth].drift;
        let depth_f = depth as f32;
        [
            (self.clock * 0.07 + depth_f * 2.1).sin() * reach,
            (self.clock * 0.055 + depth_f * 1.3).cos() * reach,
        ]
    }

    /// Move the field on by `delta` of its seconds: a cell fires on its own now
    /// and then, the signals run on, those that reach a cell make it fire and
    /// those at the end of a dendrite flash, and every light fades.
    pub fn step(&mut self, delta: f32) {
        self.clock += delta;
        self.next -= delta;
        if self.next <= 0. && !self.neurons.is_empty() {
            let at = self.rng.below(self.neurons.len());
            self.fire(at, 1., false);
            self.next = 0.5 + self.rng.unit() * 1.1;
        }
        let mut on = Vec::with_capacity(self.pulses.len());
        for mut pulse in std::mem::take(&mut self.pulses) {
            let was = pulse.at;
            pulse.at += delta * pulse.speed;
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
        let (cells, fibres, sparks) = (
            (-delta * 1.4).exp(),
            (-delta * 1.8).exp(),
            (-delta * 2.6).exp(),
        );
        for n in &mut self.neurons {
            n.lit *= cells;
            n.rest -= delta;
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

/// How the cells of one depth are scattered: the depth, the grid's cell
/// (`size` px square), the share of cells left empty, the smallest radius
/// and how much more one may be, and the area's width and height.
struct Scatter {
    depth: usize,
    size: f32,
    empty: f32,
    smallest: f32,
    spread: f32,
    width: f32,
    height: f32,
}

/// The cells of one depth, one to a cell of a grid `size` px square, some
/// cells left empty: each from its own cell's numbers, so a larger field has
/// the same cells where it had them.
fn scatter(neurons: &mut Vec<Neuron>, grid: Scatter) {
    let Scatter {
        depth,
        size,
        empty,
        smallest,
        spread,
        width,
        height,
    } = grid;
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
mod tests;
