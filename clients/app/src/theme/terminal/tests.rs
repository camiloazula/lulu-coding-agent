//! The terminal's colours: sixteen per look, contrast, the 256 table, truecolor, rows.

use agent::config::ThemePreset;

use super::*;
use crate::theme::presets;

fn every_set() -> impl Iterator<Item = (ThemePreset, Tokens)> {
    ThemePreset::ALL.into_iter().flat_map(|preset| {
        [true, false]
            .into_iter()
            .map(move |dark| (preset, presets::tokens(preset, dark)))
    })
}

fn name(preset: ThemePreset, tokens: &Tokens) -> String {
    format!("{preset:?} {}", if tokens.dark { "dark" } else { "light" })
}

/// How far apart two colours are, as the distance of their red, green and
/// blue (each 0 to 1).
fn apart(first: Colour, second: Colour) -> f32 {
    let (first, second) = (first.to_rgb(), second.to_rgb());
    ((first.r - second.r).powi(2) + (first.g - second.g).powi(2) + (first.b - second.b).powi(2))
        .sqrt()
}

#[test]
fn every_preset_in_both_modes_has_sixteen_colours_that_differ() {
    for (preset, tokens) in every_set() {
        let ansi = Ansi::of(&tokens);
        let at = name(preset, &tokens);
        for first in 0..16 {
            for second in first + 1..16 {
                let gap = apart(ansi.base(first), ansi.base(second));
                assert!(
                    gap > 0.07,
                    "{at}: colours {first} and {second} are {gap:.3} apart"
                );
            }
        }
    }
}

#[test]
fn the_text_reads_on_the_ground_and_the_cursor_is_seen() {
    for (preset, tokens) in every_set() {
        let ansi = Ansi::of(&tokens);
        let at = name(preset, &tokens);
        assert_ne!(ansi.foreground, ansi.background, "{at}");
        assert!(contrast(ansi.foreground, ansi.background) >= READS, "{at}");
        assert!(contrast(ansi.cursor, ansi.background) >= 3., "{at}");
        assert!(contrast(ansi.cursor_text, ansi.cursor) >= 3., "{at}");
        // The ground itself is not one of the sixteen, so a cell drawn
        // in a colour is a cell that shows.
        for n in 0..16 {
            assert_ne!(ansi.base(n), ansi.background, "{at}: colour {n}");
        }
    }
}

#[test]
fn the_six_hues_read_on_the_ground_and_a_bright_one_reads_more() {
    for (preset, tokens) in every_set() {
        let ansi = Ansi::of(&tokens);
        let at = name(preset, &tokens);
        for hue in 1..=6 {
            let (plain, bright) = (ansi.base(hue), ansi.base(hue + 8));
            assert!(
                contrast(plain, ansi.background) >= READS,
                "{at}: colour {hue}"
            );
            assert!(
                contrast(bright, ansi.background) > contrast(plain, ansi.background),
                "{at}: bright {hue} reads no more than {hue}"
            );
        }
    }
}

#[test]
fn black_white_and_their_bright_twins_read_as_text_and_keep_their_order() {
    for (preset, tokens) in every_set() {
        let ansi = Ansi::of(&tokens);
        let at = name(preset, &tokens);
        // Black, bright black, white and bright white: 0, 8, 7, 15.
        for n in [0, 8, 7, 15] {
            let seen = contrast(ansi.base(n), ansi.background);
            assert!(seen >= GREYS, "{at}: colour {n} reads {seen:.2}");
        }
        // Still the dark end and the light end: black, bright black,
        // white, bright white go from dark to light.
        let lightness = [0, 8, 7, 15].map(|n| ansi.base(n).to_rgb());
        let sum = |colour: gpui_kit::Rgba| colour.r + colour.g + colour.b;
        for pair in lightness.windows(2) {
            assert!(sum(pair[0]) < sum(pair[1]), "{at}: not dark to light");
        }
        // And the two ends are far apart, so black still looks black and
        // white white.
        assert!(
            apart(ansi.base(0), ansi.base(15)) > 0.3,
            "{at}: black and bright white are too close"
        );
    }
}

#[test]
fn the_palette_follows_the_look_it_is_made_from() {
    let dark = Ansi::of(&presets::tokens(ThemePreset::Lulu, true));
    let light = Ansi::of(&presets::tokens(ThemePreset::Lulu, false));
    assert_ne!(dark, light);
    assert!(dark.background.l < light.background.l);
    let other = Ansi::of(&presets::tokens(ThemePreset::Flexoki, true));
    assert_ne!(dark.base(1), other.base(1), "red is the preset's own");
}

#[test]
fn the_256_table_has_the_cube_and_the_greys() {
    let ansi = Ansi::of(&Tokens::dark());
    assert_eq!(ansi.indexed(3), ansi.base(3));
    assert_eq!(Hex::of(ansi.indexed(16)), Hex::new(0x0000_0000));
    assert_eq!(Hex::of(ansi.indexed(21)), Hex::new(0x0000_00ff));
    assert_eq!(Hex::of(ansi.indexed(196)), Hex::new(0x00ff_0000));
    assert_eq!(Hex::of(ansi.indexed(67)), Hex::new(0x005f_87af));
    assert_eq!(Hex::of(ansi.indexed(231)), Hex::new(0x00ff_ffff));
    assert_eq!(Hex::of(ansi.indexed(232)), Hex::new(0x0008_0808));
    assert_eq!(Hex::of(ansi.indexed(255)), Hex::new(0x00ee_eeee));
}

#[test]
fn a_truecolor_comes_through_whole_and_asks_answer_in_bytes() {
    let colour = Ansi::truecolor(0x12, 0xab, 0xef);
    assert_eq!(Ansi::bytes(colour), [0x12, 0xab, 0xef]);
    let ansi = Ansi::of(&Tokens::light());
    assert_eq!(Ansi::bytes(ansi.foreground).len(), 3);
    assert!(
        ansi.dimmed(ansi.foreground).l > ansi.foreground.l,
        "dim on light moves to the ground"
    );
}

#[test]
fn a_row_is_a_whole_number_of_pixels_and_grows_with_the_size() {
    let mut last = 0.;
    for px in TextSize::MIN.px()..=TextSize::MAX.px() {
        let size = TextSize::new(px).expect("in range");
        let metrics = TerminalMetrics::at(size);
        assert_eq!(metrics.line.fract(), 0.);
        assert!(metrics.line >= metrics.font, "{px}");
        assert!(metrics.line >= last, "{px}");
        last = metrics.line;
    }
}
