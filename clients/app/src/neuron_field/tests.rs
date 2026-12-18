//! The neurons' tests: the field and its cells, their fibres, signals, and what wakes them.
use super::*;

fn field() -> NeuronField {
    NeuronField::new(1180., 866.)
}

#[test]
fn the_same_size_gives_the_same_field() {
    let (first, second) = (field(), field());
    assert_eq!(first.neurons, second.neurons);
    assert_eq!(first.fibres, second.fibres);
}

#[test]
fn there_are_three_depths_with_five_near_cells() {
    let net = field();
    let at = |depth| net.neurons.iter().filter(|n| n.depth == depth).count();
    assert!(at(0) > 2 * at(1), "far {} mid {}", at(0), at(1));
    assert!(at(1) > 10, "mid {}", at(1));
    assert_eq!(at(2), NEAR.len());
    // The near cells are the largest.
    let largest_far = net
        .neurons
        .iter()
        .filter(|n| n.depth == 0)
        .map(|n| n.radius)
        .fold(0., f32::max);
    let smallest_near = net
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
    let same = |left: At, right: At| {
        left.iter()
            .zip(right)
            .all(|(left, right)| (left - right).abs() < 1e-3)
    };
    for n in small.neurons.iter().filter(|n| n.depth < 2) {
        let twin = large
            .neurons
            .iter()
            .find(|twin| twin.depth == n.depth && same(twin.at, n.at))
            .unwrap_or_else(|| panic!("{:?} moved", n.at));
        assert!((twin.turn - n.turn).abs() < 1e-6);
        assert_eq!(twin.roots.len(), n.roots.len());
        for (left, right) in n.roots.iter().zip(&twin.roots) {
            let (left, right) = (&small.fibres[*left], &large.fibres[*right]);
            assert_eq!(left.points.len(), right.points.len());
            assert!(left
                .points
                .iter()
                .zip(&right.points)
                .all(|(left_point, right_point)| same(*left_point, *right_point)));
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
    let net = field();
    for n in &net.neurons {
        assert!(n.roots.len() >= 3 + n.depth, "{} roots", n.roots.len());
        for &root in &n.roots {
            let dendrite = &net.fibres[root];
            assert!(!dendrite.is_axon());
            assert!(dendrite.widths[0] > *dendrite.widths.last().unwrap());
            assert!(dendrite
                .widths
                .iter()
                .all(|width| *width >= DEPTHS[n.depth].thinnest - 1e-4));
            assert_eq!(dendrite.points.len(), dendrite.widths.len());
            assert_eq!(dendrite.points.len(), dendrite.along.len());
        }
        for &axon in &n.axons {
            let axon_fibre = &net.fibres[axon];
            let to = axon_fibre.to.unwrap();
            assert_eq!(net.neurons[to].depth, n.depth);
            assert!(axon_fibre.length() > n.radius);
        }
    }
    assert!(net.neurons.iter().map(|n| n.axons.len()).sum::<usize>() > net.neurons.len() / 2);
    assert!(
        net.fibres.iter().any(|fibre| !fibre.branches.is_empty()),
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
    assert!(outline[4..7].iter().any(|point| point[0] > 30.5));
    assert_eq!(outline[7], [30., -1.]);
    // Inset by 1.5 the last point is too thin and is left out.
    assert_eq!(fibre.outline(1.5).len(), 3 * 2 + 3 * 2);
    assert!(fibre.outline(3.5).is_empty());

    // As triangles it covers the outline's area: a strip of two a
    // segment, and a fan of three over each cap of three points (five with
    // its two ends).
    let triangles = fibre.triangles(0.);
    assert_eq!(triangles.len(), 3 * 2 + 3 * 2);
    let area = |polygon: &[At]| {
        polygon
            .iter()
            .zip(polygon.iter().cycle().skip(1))
            .map(|(here, next)| here[0] * next[1] - next[0] * here[1])
            .sum::<f32>()
            .abs()
            / 2.
    };
    let covered: f32 = triangles.iter().map(|triangle| area(triangle)).sum();
    assert!(
        (covered - area(&fibre.outline(0.))).abs() < 0.01,
        "{covered}"
    );
    assert!(fibre.triangles(3.5).is_empty());
}

#[test]
fn a_point_along_a_fibre_is_between_its_points() {
    let net = field();
    let fibre = net.fibres.iter().find(|fibre| fibre.is_axon()).unwrap();
    assert_eq!(fibre.point_at(0.), fibre.points[0]);
    assert_eq!(
        fibre.point_at(fibre.length() + 5.),
        *fibre.points.last().unwrap()
    );
    let half = fibre.point_at(fibre.length() / 2.);
    let near = fibre
        .points
        .iter()
        .map(|point| (point[0] - half[0]).hypot(point[1] - half[1]))
        .fold(f32::MAX, f32::min);
    assert!(near < 13., "{near}");
}

#[test]
fn a_cell_that_fires_sends_signals_down_its_axons_and_rests() {
    let mut net = field();
    let at = net
        .neurons
        .iter()
        .position(|n| !n.axons.is_empty())
        .unwrap();
    net.fire(at, 1., false);
    assert!((net.neurons[at].lit - 1.).abs() < 1e-6);
    assert!(net.neurons[at].rest > 0.);
    net.step(0.001);
    assert!(!net.pulses.is_empty());
    let count = net.pulses.len();
    // Resting, it lights again but sends nothing.
    net.fire(at, 1., false);
    net.step(0.001);
    assert!(
        net.pulses.len() <= count + 1,
        "only a cell firing on its own"
    );
}

#[test]
fn a_weak_signal_lights_a_cell_without_firing_it() {
    let mut net = field();
    net.fire(3, THRESHOLD / 2., false);
    assert!(net.neurons[3].lit > 0.);
    assert!(net.neurons[3].rest <= 0.);
}

#[test]
fn a_signal_down_an_axon_reaches_the_next_cell_and_lights_it() {
    let mut net = field();
    let (from, axon) = net
        .neurons
        .iter()
        .enumerate()
        .find_map(|(at, n)| n.axons.first().map(|&axon| (at, axon)))
        .unwrap();
    let to = net.fibres[axon].to.unwrap();
    // No cell fires on its own in this test.
    net.next = f32::MAX;
    net.pulses.push(Pulse {
        fibre: axon,
        at: 0.,
        strength: 1.,
        speed: net.fibres[axon].length() * 10.,
    });
    assert!(net.neurons[to].lit < 1e-6 || from == to);
    net.step(0.11);
    assert!(net.neurons[to].lit > 0.5, "{}", net.neurons[to].lit);
    assert!(net.fibres[axon].heat > 0.5);
}

#[test]
fn a_signal_at_the_end_of_a_dendrite_flashes_and_fades() {
    let mut net = field();
    net.next = f32::MAX;
    let root = net.neurons[0].roots[0];
    net.pulses.push(Pulse {
        fibre: root,
        at: 0.,
        strength: 1.,
        speed: net.fibres[root].length() * 10.,
    });
    net.step(0.11);
    assert_eq!(net.sparks.len(), 1);
    for _ in 0..200 {
        net.step(0.05);
    }
    assert!(net.sparks.is_empty());
    assert!(net.fibres[root].heat < 0.01);
}

#[test]
fn signals_are_capped() {
    let mut net = field();
    net.next = f32::MAX;
    for at in 0..net.neurons.len() {
        net.fire(at, 1., false);
    }
    net.step(0.001);
    assert!(net.pulses.len() <= BUSY);
}

#[test]
fn the_pointer_wakes_the_cell_it_passes_and_only_one_near_it() {
    let mut net = field();
    let at = net.neurons[10].at;
    let woken = net.nearest(at, REACH).unwrap();
    assert!(net.poke(at));
    assert!(net.neurons[woken].lit > 0.8);
    assert!(!net.poke(at), "it rests");
    assert!(!net.poke([-5_000., -5_000.]), "nothing is near");
}

#[test]
fn a_key_typed_lights_a_cell_near_a_side_of_the_composer() {
    let mut net = field();
    let (middle, half) = ([net.width / 2., net.height / 2. - 48.], 380.);
    net.typed(middle, half);
    let lit: Vec<&Neuron> = net.neurons.iter().filter(|n| n.lit > 0.).collect();
    assert_eq!(lit.len(), 1);
    // Within reach of the height of the composer, never far above or below.
    assert!(
        (lit[0].at[1] - middle[1]).abs() < 260. + 40. + lit[0].radius,
        "{:?}",
        lit[0].at
    );
    // Many keys: both sides are used.
    let mut other_net = field();
    for _ in 0..60 {
        other_net.typed(middle, half);
    }
    let left = other_net
        .neurons
        .iter()
        .any(|n| n.lit > 0. && n.at[0] < middle[0] - 100.);
    let right = other_net
        .neurons
        .iter()
        .any(|n| n.lit > 0. && n.at[0] > middle[0] + 100.);
    assert!(left && right, "both sides of the composer light up");
}

#[test]
fn a_still_field_has_every_sixth_cell_lit() {
    let mut net = field();
    net.still();
    let lit = net.neurons.iter().filter(|n| n.lit > 0.).count();
    assert_eq!(lit, net.neurons.len().div_ceil(6));
}

#[test]
fn the_depths_drift_by_their_own_amounts() {
    let mut net = field();
    net.step(10.);
    for (depth, limits) in DEPTHS.iter().enumerate() {
        let [x, y] = net.drift(depth);
        assert!(x.abs() <= limits.drift && y.abs() <= limits.drift);
    }
    assert!(net.drift(2)[0].abs() > 0. || net.drift(2)[1].abs() > 0.);
}

#[test]
fn left_alone_cells_fire_on_their_own() {
    let mut net = field();
    for _ in 0..60 {
        net.step(1. / 30.);
    }
    assert!(net.neurons.iter().any(|n| n.lit > 0.));
}

/// FNV-1a, 64 bits, over `text`'s bytes.
fn digest(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// A field grown for one size and stepped ten times: every cell, fibre,
/// signal and flash and the clock, as their `Debug` writes them (an `f32`
/// as the shortest digits that read back to its bits), so to the bit. A
/// cut of the growth into parts moves statements, never a sum: the digest
/// holds. `0` prints the one the code makes.
const FIELD_DIGEST: u64 = 0x7039_36bd_d636_d4b0;

#[test]
fn a_field_grown_and_stepped_is_as_it_was_to_the_bit() {
    let mut grown = field();
    let mut written = vec![format!("{:?}\n{:?}\n", grown.neurons, grown.fibres)];
    for _ in 0..10 {
        grown.step(0.1);
        written.push(format!(
            "{:?} {:?} {:?} {:?} {:?}\n",
            grown.clock,
            grown.pulses,
            grown.sparks,
            grown
                .neurons
                .iter()
                .map(|neuron| (neuron.lit, neuron.rest))
                .collect::<Vec<_>>(),
            grown
                .fibres
                .iter()
                .map(|fibre| fibre.heat)
                .collect::<Vec<_>>(),
        ));
    }
    let made = digest(&written.concat());
    assert_ne!(FIELD_DIGEST, 0, "the digest is {made:#x}");
    assert_eq!(made, FIELD_DIGEST, "a cell or a fibre moved");
}
