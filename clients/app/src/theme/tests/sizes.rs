//! The text sizes: the scale, its table, each size whole and leaded, text that only grows.

use super::*;

#[test]
fn the_scale_is_the_spec_values() {
    let at = TextSize::DEFAULT;
    assert_eq!(TextRole::Body.size_at(at), 14.);
    assert_eq!(TextRole::Body.line_at(at), 22.);
    assert_eq!(TextRole::Ui.size_at(at), 13.);
    assert_eq!(TextRole::Meta.line_at(at), 16.);
    assert_eq!(TextRole::Body.code_size_at(at), 13., "a code span in prose");
    assert_eq!(TextRole::Ui.code_size_at(at), 12., "a path in a step row");
    assert_eq!(TextRole::Meta.code_size_at(at), 12., "never under 12");
    let mut last = f32::MAX;
    for slot in TextRole::ALL {
        let size = slot.size_at(at);
        assert!(size < last, "{slot:?} is out of order");
        assert!(size >= 12., "{slot:?} is under 12 px");
        assert_eq!(size.fract(), 0., "{slot:?} is not a whole pixel");
        assert!(slot.line_at(at) > size, "{slot:?} has no leading");
        last = size;
    }
}

/// `TextRole::ALL`'s (size, line) at one text size, then the row and control.
type Cells = ([(f32, f32); 6], f32, f32);

/// `app.md` §4's table of the scale, by text size (`Body` in pixels):
/// Title, Heading, Filter, Body, Ui and Meta as size and line, then the
/// row and the control.
const TABLE: [(u32, Cells); 5] = [
    (
        13,
        (
            [
                (17., 22.),
                (15., 20.),
                (14., 18.),
                (13., 20.),
                (12., 18.),
                (12., 16.),
            ],
            32.,
            28.,
        ),
    ),
    (
        14,
        (
            [
                (18., 24.),
                (16., 22.),
                (15., 20.),
                (14., 22.),
                (13., 20.),
                (12., 16.),
            ],
            32.,
            28.,
        ),
    ),
    (
        15,
        (
            [
                (19., 26.),
                (17., 24.),
                (16., 22.),
                (15., 24.),
                (14., 22.),
                (13., 18.),
            ],
            34.,
            30.,
        ),
    ),
    (
        16,
        (
            [
                (20., 28.),
                (18., 26.),
                (17., 24.),
                (16., 26.),
                (15., 24.),
                (14., 20.),
            ],
            36.,
            32.,
        ),
    ),
    (
        17,
        (
            [
                (21., 30.),
                (19., 28.),
                (18., 26.),
                (17., 28.),
                (16., 26.),
                (15., 22.),
            ],
            38.,
            34.,
        ),
    ),
];

#[test]
fn the_text_sizes_are_built_only_valid() {
    assert_eq!(TextSize::DEFAULT.px(), 14);
    assert_eq!(TextSize::default(), TextSize::DEFAULT);
    assert!(TextSize::DEFAULT.is_default());
    assert_eq!(every_size().count(), 5);
    assert_eq!(every_size().next(), Some(TextSize::MIN));
    assert_eq!(every_size().last(), Some(TextSize::MAX));
    for px in [0, 12, 18, 99, u32::MAX] {
        assert_eq!(TextSize::new(px), None, "{px} is not a size");
    }
    assert_eq!(TextSize::clamped(0), TextSize::MIN);
    assert_eq!(TextSize::clamped(12), TextSize::MIN);
    assert_eq!(TextSize::clamped(16).px(), 16, "in range is kept");
    assert_eq!(TextSize::clamped(18), TextSize::MAX);
    assert_eq!(TextSize::clamped(u32::MAX), TextSize::MAX);
    assert_eq!(Tokens::dark().size, TextSize::DEFAULT);
    assert_eq!(Tokens::light().size, TextSize::DEFAULT);
}

#[test]
fn larger_and_smaller_step_one_pixel_and_stop_at_the_ends() {
    assert_eq!(TextSize::DEFAULT.larger().map(TextSize::px), Some(15));
    assert_eq!(TextSize::DEFAULT.smaller().map(TextSize::px), Some(13));
    assert_eq!(TextSize::MAX.larger(), None, "nothing past the largest");
    assert_eq!(TextSize::MIN.smaller(), None, "nothing under the smallest");
    for size in every_size() {
        if let Some(up) = size.larger() {
            assert_eq!(up.smaller(), Some(size));
        }
    }
}

#[test]
fn the_table_is_what_the_rule_gives() {
    for (px, (slots, row, control)) in TABLE {
        let size = TextSize::new(px).expect("in range");
        for (slot, (text, line)) in TextRole::ALL.into_iter().zip(slots) {
            assert_eq!(slot.size_at(size), text, "{slot:?} size at {px}");
            assert_eq!(slot.line_at(size), line, "{slot:?} line at {px}");
        }
        assert_eq!(space::row(size), row, "row at {px}");
        assert_eq!(space::control(size), control, "control at {px}");
    }
}

#[test]
fn the_default_size_is_todays_scale() {
    let today = [
        (TextRole::Title, 18., 24., 17.),
        (TextRole::Heading, 16., 22., 15.),
        (TextRole::Filter, 15., 20., 14.),
        (TextRole::Body, 14., 22., 13.),
        (TextRole::Ui, 13., 20., 12.),
        (TextRole::Meta, 12., 16., 12.),
    ];
    for (slot, text, line, code) in today {
        assert_eq!(slot.size_at(TextSize::DEFAULT), text, "{slot:?}");
        assert_eq!(slot.line_at(TextSize::DEFAULT), line, "{slot:?}");
        assert_eq!(slot.code_size_at(TextSize::DEFAULT), code, "{slot:?}");
    }
    assert_eq!(space::row(TextSize::DEFAULT), 32.);
    assert_eq!(space::control(TextSize::DEFAULT), 28.);
    assert_eq!(space::compact(TextSize::DEFAULT), 24.);
    assert_eq!(
        TextSize::DEFAULT.rem(),
        TextRole::Ui.size_at(TextSize::DEFAULT),
        "today's rem"
    );
}

#[test]
fn every_size_keeps_the_scale_whole_ordered_and_leaded() {
    for size in every_size() {
        let mut last = f32::MAX;
        for slot in TextRole::ALL {
            let (text, line, code) = (
                slot.size_at(size),
                slot.line_at(size),
                slot.code_size_at(size),
            );
            let at = format!("{slot:?} at {}", size.px());
            assert_eq!(text.fract(), 0., "{at}: not a whole pixel");
            assert_eq!(code.fract(), 0., "{at}: code is not a whole pixel");
            assert!(text >= 12. && code >= 12., "{at}: under 12 px");
            assert!(code <= text, "{at}: code is over its text");
            assert!(line > text, "{at}: no leading");
            assert_eq!(line % 2., 0., "{at}: the line is odd");
            assert!(text <= last, "{at}: out of order");
            if text > 12. && last > 12. {
                assert!(text < last, "{at}: ties above the floor");
            }
            last = text;
        }
    }
}

#[test]
fn every_size_keeps_its_text_inside_its_boxes() {
    for size in every_size() {
        let at = size.px();
        assert!(
            TextRole::Ui.line_at(size) <= space::control(size),
            "a Ui line does not fit a control at {at}"
        );
        assert!(
            2. * size.rem() <= space::control(size),
            "two rem do not fit a control at {at}"
        );
        assert!(space::control(size) < space::row(size), "{at}");
        assert!(
            TextRole::Ui.line_at(size) + 4. <= space::compact(size),
            "a Ui line and its borders do not fit a compact box at {at}"
        );
        assert!(space::compact(size) < space::control(size), "{at}");
        assert!(size.rem() >= 13., "the rem is under 13 at {at}");
        assert_eq!(size.rem(), TextRole::Ui.size_at(size).max(13.), "{at}");
    }
}

#[test]
fn text_grows_and_never_shrinks_with_the_size() {
    let sizes: Vec<TextSize> = every_size().collect();
    for pair in sizes.windows(2) {
        for slot in TextRole::ALL {
            assert!(slot.size_at(pair[1]) >= slot.size_at(pair[0]), "{slot:?}");
            assert!(slot.line_at(pair[1]) >= slot.line_at(pair[0]), "{slot:?}");
        }
        assert!(space::row(pair[1]) >= space::row(pair[0]));
        assert!(space::control(pair[1]) >= space::control(pair[0]));
    }
}
