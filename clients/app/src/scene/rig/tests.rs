//! The critter's rig: its nine layers, the eyes, limbs sent and turned, the soma, fading.

use super::*;

fn close(actual: [f32; 2], expected: [f32; 2]) -> bool {
    (actual[0] - expected[0]).abs() < 0.01 && (actual[1] - expected[1]).abs() < 0.01
}

fn layer<'a>(rigged: &'a Rigged, name: &str) -> Option<&'a RigLayer> {
    rigged.layers.iter().find(|layer| layer.name == name)
}

#[test]
fn the_critter_at_rest_is_nine_layers_with_the_open_eyes() {
    let rigged = rig(&Body::REST);
    let names: Vec<_> = rigged.layers.iter().map(|layer| layer.name).collect();
    assert_eq!(
        names,
        ["limb:ul", "limb:ur", "limb:l", "limb:r", "limb:ll", "limb:lr", "soma", "eyes"],
        "eight drawn: the shut eyes are faded out"
    );
    for layer in &rigged.layers {
        assert!(layer
            .at
            .apply([100., 100.])
            .iter()
            .all(|number| number.is_finite()));
    }
    // At rest every hand is where its limb ends.
    for limb in Limb::ALL {
        assert!(close(rigged.hand(limb), limb.ends().1), "{limb:?}");
    }
}

#[test]
fn shutting_the_eyes_swaps_the_layer() {
    let rigged = rig(&Body {
        shut: true,
        ..Body::REST
    });
    assert!(layer(&rigged, "eyes").is_none());
    assert!(layer(&rigged, "lids").is_some());
}

#[test]
fn a_limb_sent_to_a_point_ends_on_it_whatever_the_critter_does() {
    let target = [150., 324.];
    for body in [
        Body::REST,
        Body {
            sy: 0.9,
            ..Body::REST
        },
        Body {
            whole: Whole {
                x: 6.,
                y: -14.,
                rotation: 4.,
            },
            sy: 1.05,
            ..Body::REST
        },
    ] {
        let rigged = rig(&body.with(Limb::Left, Reach::To(target)));
        assert!(
            close(rigged.hand(Limb::Left), target),
            "{:?}",
            rigged.hand(Limb::Left)
        );
        // The limb's drawing ends there too: its tip, moved by its layer.
        let tip = layer(&rigged, "limb:l")
            .unwrap()
            .at
            .apply(Limb::Left.ends().1);
        assert!(close(tip, target), "{tip:?}");
    }
}

#[test]
fn a_turned_limb_keeps_its_root_and_swings_its_end() {
    let rigged = rig(&Body::REST.with(Limb::Right, Reach::Turn(90.)));
    // The right limb leaves at (396, 210) and is 111 long: turned 90
    // degrees clockwise it points down.
    assert!(
        close(rigged.hand(Limb::Right), [396., 321.]),
        "{:?}",
        rigged.hand(Limb::Right)
    );
    let root = layer(&rigged, "limb:r").unwrap().at.apply([396., 210.]);
    assert!(close(root, [396., 210.]), "{root:?}");
}

#[test]
fn squashing_the_soma_scales_it_about_its_base() {
    let rigged = rig(&Body {
        sy: 0.9,
        ..Body::REST
    });
    let soma = layer(&rigged, "soma").unwrap();
    let base = soma.at.apply(BASE);
    assert!(close(base, BASE), "the base stays: {base:?}");
    let top = soma.at.apply([270., 60.]);
    assert!((top[1] - (360. - 300. * 0.9)).abs() < 0.01, "{top:?}");
    // Wider by 0.6 of what it lost in height.
    let side = soma.at.apply([420., 360.]);
    assert!((side[0] - (270. + 150. * 1.06)).abs() < 0.01, "{side:?}");
}

#[test]
fn a_layer_that_has_faded_out_is_not_drawn() {
    assert!(put(
        "x",
        SOMA,
        LayerPaint::Orange,
        [0., 0.],
        Move {
            opacity: 0.004,
            ..Move::REST
        },
        None
    )
    .is_none());
    assert!(put(
        "x",
        SOMA,
        LayerPaint::Orange,
        [0., 0.],
        Move {
            opacity: 0.5,
            ..Move::REST
        },
        None
    )
    .is_some());
}
