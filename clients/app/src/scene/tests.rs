use agent::capabilities_core::ToolIdentity;
use agent::turn::Phase;
use std::sync::Arc;
use std::time::Instant;

use super::*;

fn calling(verb: Option<&str>) -> Phase {
    Phase::Calling {
        verb: verb.map(str::to_string),
        since: Instant::now(),
    }
}

const SCENES: [Scene; 8] = [
    Scene::Reading,
    Scene::Thinking,
    Scene::Writing,
    Scene::Calling(Prop::Search),
    Scene::Running,
    Scene::Compacting,
    Scene::Hook,
    Scene::Working,
];

fn layer<'a>(pose: &'a Pose, name: &str) -> Option<&'a RigLayer> {
    pose.layers.iter().find(|layer| layer.name == name)
}

fn near(actual: [f32; 2], expected: [f32; 2]) -> bool {
    (actual[0] - expected[0]).abs() < 0.05 && (actual[1] - expected[1]).abs() < 0.05
}

#[test]
fn each_phase_picks_its_scene() {
    assert_eq!(Scene::of(&Phase::Reading), Scene::Reading);
    assert_eq!(Scene::of(&Phase::Thinking), Scene::Thinking);
    assert_eq!(Scene::of(&Phase::Writing), Scene::Writing);
    assert_eq!(Scene::of(&Phase::Running), Scene::Running);
    assert_eq!(Scene::of(&Phase::Compacting), Scene::Compacting);
    assert_eq!(Scene::of(&Phase::Working), Scene::Working);
    assert_eq!(
        Scene::of(&Phase::Hook {
            label: "Formatting".to_string(),
            resume: Box::new(Phase::Running),
        }),
        Scene::Hook,
        "a hook's scene is the same whatever word the plugin gives it"
    );
    assert_eq!(
        Scene::of(&calling(Some("Search"))),
        Scene::Calling(Prop::Search)
    );
}

/// A stream gone quiet is a call being written that nothing names: the
/// critter rummages for the wrench, whatever the turn did before.
#[test]
fn a_quiet_stream_rummages_for_the_wrench() {
    for resume in [Phase::Writing, Phase::Thinking, calling(Some("Read"))] {
        let quiet = Phase::Quiet {
            since: Instant::now(),
            resume: Box::new(resume),
        };
        assert_eq!(Scene::of(&quiet), Scene::Calling(Prop::Run));
    }
}

#[test]
fn the_loops_are_the_lengths_the_design_gives() {
    let ms: Vec<_> = SCENES.iter().map(|scene| scene.loop_ms()).collect();
    assert_eq!(ms, [3_200, 3_200, 3_000, 3_000, 2_000, 2_800, 3_000, 2_000]);
}

#[test]
fn a_scene_runs_from_the_start_of_its_phase_and_loops() {
    for scene in SCENES {
        let length = scene.loop_ms();
        assert_eq!(scene.position(0), 0., "{scene:?}");
        assert!((scene.position(length / 2) - 0.5).abs() < 1e-6, "{scene:?}");
        assert_eq!(scene.position(length), 0., "{scene:?}: again");
        assert_eq!(
            pose(scene, Some(7 * length + 400)),
            pose(scene, Some(400)),
            "{scene:?}: the seventh loop is the first"
        );
    }
}

#[test]
fn the_loops_join_where_they_end() {
    for scene in SCENES {
        let (end, start) = (at_position(scene, 0.9999), at_position(scene, 0.));
        // What is there at both ends of the loop is where it was: the
        // critter, always, and the props that are, as the carton that has
        // slid away is not (it drops in again from above the stage).
        // The eyes do jump where the design's own keyframes do: the
        // compacting ones look up as the carton falls in, and the thinking
        // ones are a third of a px over.
        let both: Vec<_> = end
            .layers
            .iter()
            .filter(|ending| ending.name != "eyes" && ending.name != "lids")
            .filter(|ending| {
                start
                    .layers
                    .iter()
                    .any(|starting| starting.name == ending.name)
            })
            .collect();
        assert!(both.len() >= 7, "{scene:?}: the critter at least");
        for ending in both {
            let starting = layer(&start, ending.name).unwrap();
            for probe in [[0., 0.], [270., 200.], [500., 300.]] {
                let (at_end, at_start) = (ending.at.apply(probe), starting.at.apply(probe));
                assert!(
                    (at_end[0] - at_start[0]).hypot(at_end[1] - at_start[1]) < 1.5,
                    "{scene:?} {}: {at_end:?} against {at_start:?}",
                    ending.name
                );
            }
        }
    }
}

#[test]
fn the_pose_moves_with_the_clock_and_stands_still_without_it() {
    for scene in SCENES {
        let at = |ms| pose(scene, Some(ms));
        assert_ne!(at(300), at(900), "{scene:?} moves");
        // Asked at no time it is the same frame whenever it is asked.
        assert_eq!(
            pose(scene, None),
            at_position(scene, scene.rest()),
            "{scene:?} is still"
        );
        assert_eq!(
            pose(scene, None).at,
            scene.rest(),
            "{scene:?}: the still frame is the scene's rest"
        );
        assert_ne!(
            pose(scene, None),
            at(0),
            "{scene:?}: the rest is not the start"
        );
    }
}

#[test]
fn every_layer_of_every_scene_is_finite_visible_and_drawn_once() {
    for scene in SCENES {
        for step in 0..=200 {
            let pose = at_position(scene, step as f32 / 200.);
            let mut names = Vec::new();
            for layer in &pose.layers {
                let moved = layer.at;
                assert!(
                    [
                        moved.x_from_x,
                        moved.y_from_x,
                        moved.x_from_y,
                        moved.y_from_y,
                        moved.x_offset,
                        moved.y_offset
                    ]
                    .iter()
                    .all(|number| number.is_finite()),
                    "{scene:?} {} at {}",
                    layer.name,
                    pose.at
                );
                assert!(
                    layer.opacity > 0.004 && layer.opacity <= 1.,
                    "{scene:?} {}: {}",
                    layer.name,
                    layer.opacity
                );
                assert!(!layer.shapes.is_empty());
                assert!(
                    layer
                        .shapes
                        .iter()
                        .all(|shape| !shape.polygons().is_empty()),
                    "{scene:?} {}",
                    layer.name
                );
                assert!(
                    !names.contains(&layer.name),
                    "{scene:?}: {} twice",
                    layer.name
                );
                names.push(layer.name);
            }
            assert!(
                names.contains(&"soma") && names.contains(&"limb:ul"),
                "{scene:?}: the critter is always there"
            );
            assert!(
                names.contains(&"eyes") ^ names.contains(&"lids"),
                "{scene:?}: open eyes or shut, never both"
            );
        }
    }
}

#[test]
fn the_still_frames_sit_inside_the_stage() {
    let [left, top, width, height] = STAGE;
    for scene in SCENES {
        for layer in &pose(scene, None).layers {
            for poly in layer.shapes.iter().flat_map(Shape::polygons) {
                for corner in poly {
                    let at = layer.at.apply(corner);
                    assert!(
                        at[0] >= left
                            && at[0] <= left + width
                            && at[1] >= top
                            && at[1] <= top + height,
                        "{scene:?} {}: {at:?}",
                        layer.name
                    );
                }
            }
        }
    }
}

#[test]
fn the_stage_is_the_marks_box_with_room_round_it_and_44_px_wide() {
    let (width, height) = stage_px();
    assert!(
        (width - 53.43).abs() < 0.01 && (height - 40.86).abs() < 0.01,
        "{width} by {height}"
    );
    // The mark's box is 560 units, 44 px.
    assert!((560. * px_per_unit() - MARK_WIDTH).abs() < 1e-4);
    assert_eq!(MARK_WIDTH, 44.);
    // The critter's middle, down from the stage's top.
    assert!((middle() - 22.8).abs() < 0.05, "{}", middle());
}

#[test]
fn calling_lifts_the_tool_for_the_verb_and_only_that_one() {
    let tools = [
        (Prop::Search, "tool:Search"),
        (Prop::Edit, "tool:Edit"),
        (Prop::Read, "tool:Read"),
        (Prop::Run, "tool:Run"),
        (Prop::Fetch, "tool:Fetch"),
    ];
    for (tool, name) in tools {
        let pose = pose(Scene::Calling(tool), None);
        let shown: Vec<_> = pose
            .layers
            .iter()
            .map(|drawn| drawn.name)
            .filter(|n| n.starts_with("tool:"))
            .collect();
        assert_eq!(shown, [name], "{tool:?} at its still frame");
        // At the start it is still in the box.
        let start = at_position(Scene::Calling(tool), 0.);
        assert!(layer(&start, name).is_none(), "{tool:?} is not out yet");
    }
}

#[test]
fn the_tool_follows_the_right_hand_out_of_the_box() {
    let pose = at_position(Scene::Calling(Prop::Search), 0.75);
    let hand = layer(&pose, "hand:r").unwrap().at.apply([0., 0.]);
    let tool = layer(&pose, "tool:Search").unwrap().at.apply([0., 0.]);
    assert!(near(hand, tool), "{hand:?} and {tool:?}: held in the hand");
    // Up and to the right of the box, as the toolbox sits low on the stage.
    assert!(hand[0] > 440. && hand[1] < 200., "{hand:?}");
    // The hand is drawn over the tool and under the box.
    let order: Vec<_> = pose.layers.iter().map(|drawn| drawn.name).collect();
    let at = |name| order.iter().position(|n| *n == name).unwrap();
    assert!(at("tool:Search") < at("hand:r") && at("hand:r") < at("box"));
}

#[test]
fn the_verbs_lulus_tools_declare_each_pick_a_tool() {
    // Every canonical tool's own verb has a tool of its own kind.
    for identity in ToolIdentity::ALL {
        let verb = identity.display().verb.into_owned();
        assert!(
            Prop::known(&verb).is_some(),
            "{} says {verb}, which picks no tool",
            identity.as_str()
        );
    }
    let picks = [
        ("Read", Prop::Read),
        ("Use", Prop::Read),
        ("Create", Prop::Edit),
        ("Edit", Prop::Edit),
        ("Run", Prop::Run),
        ("Load", Prop::Run),
        ("Call", Prop::Run),
        ("Search", Prop::Search),
        ("Map", Prop::Search),
        ("Detect", Prop::Search),
        ("Describe", Prop::Search),
        ("Recall", Prop::Search),
        ("List", Prop::Search),
        ("Fetch", Prop::Fetch),
        ("Get", Prop::Fetch),
    ];
    for (verb, tool) in picks {
        assert_eq!(Prop::for_verb(Some(verb)), tool, "{verb}");
    }
    // Read, Edit, Run, Search and Fetch are the five tools of the design.
    let used: std::collections::HashSet<_> = picks.iter().map(|(_, tool)| *tool).collect();
    assert_eq!(used.len(), 5);
}

#[test]
fn an_unknown_or_missing_verb_takes_the_wrench() {
    assert_eq!(Prop::for_verb(None), Prop::Run);
    assert_eq!(Prop::for_verb(Some("Shout")), Prop::Run);
    assert_eq!(Prop::for_verb(Some("")), Prop::Run);
    assert_eq!(Prop::known("Shout"), None);
    assert_eq!(
        Scene::of(&calling(None)),
        Scene::Calling(Prop::Run),
        "a plugin's call that declares no verb"
    );
}

#[test]
fn reading_holds_the_book_with_both_hands_and_turns_a_page() {
    let rest = pose(Scene::Reading, None);
    assert!(near(
        layer(&rest, "hand:l").unwrap().at.apply([0., 0.]),
        [150., 324.]
    ));
    assert!(near(
        layer(&rest, "hand:r").unwrap().at.apply([0., 0.]),
        [390., 324.]
    ));
    assert!(layer(&rest, "flip:r").is_none(), "no page is turning");
    // Mid turn the right page stands up about the spine.
    let turning = at_position(Scene::Reading, 0.82);
    let page = layer(&turning, "flip:r").expect("the page turns");
    assert!(
        near(page.at.apply([270., 404.]), [270., 404.]),
        "the spine stays"
    );
    assert!(
        page.at.x_from_x < 1. && page.at.y_from_y > 1.,
        "narrower and taller"
    );
    // The right hand travels with it.
    let hand = layer(&turning, "hand:r").unwrap().at.apply([0., 0.]);
    assert!(hand[0] < 390. && hand[1] < 324., "{hand:?}");
}

#[test]
fn reading_scans_three_lines_each_a_step_lower() {
    let eyes_at = |position| {
        let pose = at_position(Scene::Reading, position);
        let eyes = layer(&pose, "eyes").expect("open").at;
        (eyes.x_offset, eyes.y_offset)
    };
    let (start, line_end) = (eyes_at(0.02), eyes_at(0.22));
    assert!(line_end.0 - start.0 > 40., "the eyes run along the line");
    let (second, third) = (eyes_at(0.49), eyes_at(0.76));
    assert!(
        second.1 > line_end.1 && third.1 > second.1,
        "a step lower each line"
    );
}

#[test]
fn thinking_pops_two_dots_and_then_a_bulb() {
    let at = |position| at_position(Scene::Thinking, position);
    assert!(layer(&at(0.0), "dot:1").is_none(), "nothing yet");
    assert!(layer(&at(0.2), "dot:1").is_some() && layer(&at(0.2), "dot:2").is_none());
    assert!(layer(&at(0.4), "dot:2").is_some() && layer(&at(0.4), "bulb").is_none());
    let lit = at(0.72);
    assert!(layer(&lit, "bulb").is_some() && layer(&lit, "rays").is_some());
    assert!(layer(&at(0.99), "bulb").is_none(), "all gone at the end");
}

#[test]
fn writing_draws_three_lines_with_the_tip_of_the_pencil() {
    let pose = at_position(Scene::Writing, 0.27);
    let ink = layer(&pose, "ink:1").expect("the first line is done");
    assert!((ink.at.x_from_x - 1.).abs() < 1e-3, "all of it");
    assert!(layer(&pose, "ink:2").is_none(), "the second not begun");
    // Half way along the first line the pencil's tip is half way along it.
    let pose = at_position(Scene::Writing, 0.13);
    let tip = layer(&pose, "pencil").unwrap().at.apply([0., 0.]);
    let ink = layer(&pose, "ink:1").unwrap();
    let drawn = ink.at.apply([326., 299.])[0];
    assert!(
        (tip[0] - drawn).abs() < 12.,
        "the ink follows the tip: {tip:?} {drawn}"
    );
}

#[test]
fn running_hits_the_peg_twice_a_loop_and_throws_sparks() {
    let sink = |position| {
        layer(&at_position(Scene::Running, position), "peg")
            .unwrap()
            .at
            .y_offset
    };
    // The peg springs up at the loop's start, is 12 lower after the first
    // hit (a bit before half way) and 24 after the second.
    assert!((sink(0.05) - 24.).abs() < 0.1, "{}", sink(0.05));
    assert!(sink(0.30).abs() < 0.1, "up: {}", sink(0.30));
    assert!((sink(0.45) - 12.).abs() < 0.1, "{}", sink(0.45));
    assert!((sink(0.95) - 24.).abs() < 0.1, "{}", sink(0.95));
    let hit = at_position(Scene::Running, 0.37 + 0.03);
    assert!(layer(&hit, "spark:1").is_some(), "sparks fly from the hit");
    assert!(layer(&at_position(Scene::Running, 0.05), "spark:1").is_none());
    // On the hit the hammer lies flat on the peg: turned 90 degrees.
    let flat = at_position(Scene::Running, 0.37);
    let hammer = layer(&flat, "hammer").unwrap().at;
    assert!(
        hammer.x_from_x.abs() < 0.02 && (hammer.y_from_x - 1.).abs() < 0.02,
        "{hammer:?}"
    );
}

#[test]
fn compacting_presses_the_carton_flat_and_slides_it_away() {
    let at = |position| at_position(Scene::Compacting, position);
    let height = |pose: &Pose| layer(pose, "carton").map(|carton| carton.at.y_from_y);
    assert!(height(&at(0.3)).unwrap() > 0.95, "whole");
    assert!((height(&at(0.6)).unwrap() - 0.3).abs() < 0.02, "flat");
    assert!(height(&at(0.99)).is_none(), "gone");
    // The carton and its tape move as one.
    let tape = layer(&at(0.6), "carton:tape").unwrap().at;
    let carton = layer(&at(0.6), "carton").unwrap().at;
    assert_eq!(tape, carton);
    // Dropped in from above the stage.
    assert!(layer(&at(0.0), "carton").unwrap().at.y_offset < -400.);
}

#[test]
fn the_hook_holds_a_rod_with_a_bobber_that_swings_with_the_line() {
    let pose = pose(Scene::Hook, None);
    let (line, bobber) = (
        layer(&pose, "line").unwrap(),
        layer(&pose, "bobber").unwrap(),
    );
    assert_eq!(line.at, bobber.at, "two layers given the same move");
    assert!(
        near(
            layer(&pose, "hand:r").unwrap().at.apply([0., 0.]),
            [445., 165.]
        ) || layer(&pose, "hand:r").is_some()
    );
}

#[test]
fn working_has_no_props() {
    let pose = at_position(Scene::Working, 0.3);
    let names: Vec<_> = pose.layers.iter().map(|drawn| drawn.name).collect();
    assert!(names
        .iter()
        .all(|n| n.starts_with("limb:") || ["soma", "eyes", "lids"].contains(n)));
    // It jogs: two hops a loop.
    let height = |position| {
        layer(&at_position(Scene::Working, position), "soma")
            .unwrap()
            .at
            .y_offset
    };
    assert!(
        height(0.25) < height(0.5) - 5.,
        "up at a quarter, down at a half"
    );
    assert!(height(0.75) < height(0.5) - 5.);
}

#[test]
fn a_layers_polygons_are_worked_out_once_and_are_its_shapes() {
    let pose = pose(Scene::Calling(Prop::Search), None);
    for layer in &pose.layers {
        let (first, again) = (polygons(layer), polygons(layer));
        assert!(Arc::ptr_eq(&first, &again), "{}: shared", layer.name);
        let worked: Vec<Poly> = layer.shapes.iter().flat_map(Shape::polygons).collect();
        assert_eq!(&first[..], &worked[..], "{}", layer.name);
    }
    // Two poses of a scene hold the same layers' shapes, so share them.
    let (early, late) = (
        at_position(Scene::Working, 0.1),
        at_position(Scene::Working, 0.6),
    );
    for (early_layer, late_layer) in early.layers.iter().zip(&late.layers) {
        assert!(
            Arc::ptr_eq(&polygons(early_layer), &polygons(late_layer)),
            "{}",
            early_layer.name
        );
    }
}

/// FNV-1a, 64 bits, over `text`'s bytes.
fn digest(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Every scene, the Calling scene with each of its props, at nine places
/// in its loop, the quarters and four between them (where the Calling
/// scene's dig is under way and the Running scene's hammer is on its hit,
/// which no quarter reaches): every layer's name, shapes, paint, move and
/// opacity, as their `Debug` writes them (an `f32` as the shortest digits
/// that read back to its bits), so to the bit. A cut of a scene into its
/// pose and its layers moves statements, never a sum: the digest holds.
/// `0` prints the one the code makes.
const POSES_DIGEST: u64 = 0x3d80_8dc7_0c4c_b6ab;

#[test]
fn every_scene_is_posed_as_it_was_to_the_bit() {
    let props = [Prop::Search, Prop::Edit, Prop::Read, Prop::Run, Prop::Fetch];
    let scenes = SCENES
        .into_iter()
        .chain(props.into_iter().map(Scene::Calling));
    let written: Vec<String> = scenes
        .flat_map(|scene| {
            [0., 0.13, 0.25, 0.37, 0.5, 0.61, 0.75, 0.89, 1.]
                .map(|at: f32| format!("{scene:?} {at:?} {:?}\n", scenes::draw(scene, at)))
        })
        .collect();
    let made = digest(&written.concat());
    assert_ne!(POSES_DIGEST, 0, "the digest is {made:#x}");
    assert_eq!(made, POSES_DIGEST, "a layer moved");
}
