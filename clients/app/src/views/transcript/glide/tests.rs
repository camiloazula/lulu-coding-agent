//! Pins of a wheel's notch spread over frames: all of it in the end, fast
//! first, turned back at once, never jumping after a stall.

use super::*;

/// Steps at 120 Hz from `start` until the move is over: each step.
fn run(glide: &mut Glide, start: Instant) -> Vec<f32> {
    let mut steps = Vec::new();
    let mut now = start;
    while glide.is_moving() && steps.len() < 1_000 {
        steps.push(glide.step(now).1);
        now += Duration::from_micros(8_333);
    }
    steps
}

#[test]
fn a_notch_moves_by_all_of_it_over_a_few_frames() {
    let mut glide = Glide::default();
    glide.add((0., 60.));
    let steps = run(&mut glide, Instant::now());
    let moved: f32 = steps.iter().sum();
    assert!((moved - 60.).abs() < 1e-3, "moved {moved}");
    assert!(steps.len() > 4 && steps.len() < 40, "{steps:?}");
    // Fast at first, slowing.
    assert!(steps
        .windows(2)
        .take(steps.len() - 2)
        .all(|pair| pair[0] >= pair[1]));
    assert!(steps[0] < 60. / 2.);
}

#[test]
fn a_notch_the_other_way_drops_what_was_left() {
    let mut glide = Glide::default();
    glide.add((0., 60.));
    let first = glide.step(Instant::now()).1;
    assert!(first > 0.);
    glide.add((0., -20.));
    let back: f32 = run(&mut glide, Instant::now()).iter().sum();
    assert!((back + 20.).abs() < 1e-3, "moved {back}");
}

#[test]
fn notches_the_same_way_add_up() {
    let mut glide = Glide::default();
    glide.add((0., 20.));
    glide.add((0., 20.));
    let moved: f32 = run(&mut glide, Instant::now()).iter().sum();
    assert!((moved - 40.).abs() < 1e-3);
}

#[test]
fn whole_steps_add_up_to_the_notch() {
    let mut glide = Glide::default();
    glide.add((0., 47.));
    let mut now = Instant::now();
    let mut moved = 0.;
    while glide.is_moving() {
        let step = glide.step_whole(now).1;
        assert_eq!(step, step.round());
        moved += step;
        now += Duration::from_micros(8_333);
    }
    assert!((moved - 47.).abs() < 0.5_f32, "moved {moved}");
}

#[test]
fn a_stall_does_not_jump_to_the_end() {
    let mut glide = Glide::default();
    glide.add((0., 100.));
    let start = Instant::now();
    glide.step(start);
    let after_stall = glide.step(start + Duration::from_secs(1)).1;
    assert!(after_stall < 100., "{after_stall}");
    assert!(glide.is_moving());
}

#[test]
fn a_stopped_glide_moves_nothing() {
    let mut glide = Glide::default();
    glide.add((5., 0.));
    glide.stop();
    assert!(!glide.is_moving());
    assert_eq!(glide.step(Instant::now()), (0., 0.));
}
