//! The neurons' tests: the field and its cells, their fibres, signals, and what wakes them.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;

fn field() -> NeuronField {
    NeuronField::new(1180., 866.)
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
    let small = NeuronField::new(800., 600.);
    let large = NeuronField::new(1600., 600.);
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
    let mut new = NeuronField::new(1300., 900.);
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
