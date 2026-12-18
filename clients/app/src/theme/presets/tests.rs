//! The colour presets: each is its table, one rule for the tints, accents, names, swatches.

use super::super::library_theme::hex;
use super::*;

/// A preset's palette in the order of [`ModeColours`]'s fields, as `#rrggbb`.
fn nineteen(tokens: &Tokens) -> [String; 19] {
    [
        tokens.bg,
        tokens.sunk,
        tokens.surface,
        tokens.line,
        tokens.text,
        tokens.muted,
        tokens.hint,
        tokens.accent,
        tokens.glint,
        tokens.ok,
        tokens.warn,
        tokens.err,
        tokens.ahead,
        tokens.mode_manual,
        tokens.mode_auto,
        tokens.mode_bypass,
        tokens.tag_path,
        tokens.chip_image,
        tokens.chip_paste,
    ]
    .map(hex)
}

/// Each preset's colours as `app.md` §4 writes them, dark then light, in
/// the order `bg sunk surface line text muted hint accent glint ok warn
/// err ahead mode_manual mode_auto mode_bypass tag_path chip_image
/// chip_paste`. A new preset is one more row here.
const TABLES: &[(ThemePreset, [&str; 19], [&str; 19])] = &[
    (
        ThemePreset::Lulu,
        [
            "#161719", "#111214", "#1c1d20", "#26282c", "#e3e4e6", "#8a8d93", "#5f626a", "#ff7033",
            "#ffc6a8", "#8fc26b", "#e0b24a", "#ff5c5c", "#a78bfa", "#b5d46a", "#5b9cff", "#ff5c5c",
            "#86aaf5", "#f2c4a2", "#7fcfc8",
        ],
        [
            "#fafafa", "#f2f2f3", "#ffffff", "#e0e0e3", "#2a2b2e", "#717379", "#9a9ca3", "#b63c0a",
            "#f2905e", "#3f8f2f", "#a66f00", "#d92d20", "#7c3aed", "#5e7f12", "#2563eb", "#d92d20",
            "#1e4ed0", "#7a3514", "#146e68",
        ],
    ),
    (
        ThemePreset::TokyoNight,
        [
            "#1a1b26", "#16161e", "#202330", "#2b2b3b", "#c0caf5", "#9aa5ce", "#565f89", "#7aa2f7",
            "#dde7fd", "#9ece6a", "#e0af68", "#f7768e", "#bb9af7", "#9ece6a", "#7dcfff", "#f7768e",
            "#7dcfff", "#ff9e64", "#73daca",
        ],
        [
            "#e6e7ed", "#d6d8df", "#f3f3f6", "#c1c2c7", "#343b58", "#4a5272", "#868891", "#2959aa",
            "#81a5e1", "#385f0d", "#8f5e15", "#8c4351", "#5a3e8e", "#385f0d", "#0f4b6e", "#8c4351",
            "#0f4b6e", "#965027", "#33635c",
        ],
    ),
    (
        ThemePreset::Catppuccin,
        [
            "#1e1e2e", "#181825", "#313244", "#45475a", "#cdd6f4", "#a6adc8", "#6c7086", "#cba6f7",
            "#ecdefc", "#a6e3a1", "#f9e2af", "#f38ba8", "#cba6f7", "#a6e3a1", "#89b4fa", "#f38ba8",
            "#89b4fa", "#fab387", "#94e2d5",
        ],
        [
            "#eff1f5", "#e6e9ef", "#f7f8fa", "#ccd0da", "#4c4f69", "#5c5f77", "#8c8fa1", "#8839ef",
            "#d7bdfa", "#3f9e2a", "#c27b19", "#d20f39", "#8839ef", "#3f9e2a", "#1e66f5", "#d20f39",
            "#1e66f5", "#f15901", "#179299",
        ],
    ),
    (
        ThemePreset::Flexoki,
        [
            "#100f0f", "#0c0c0c", "#1c1b1a", "#282726", "#cecdc3", "#878580", "#575653", "#ce5d97",
            "#e9b7d1", "#879a39", "#d0a215", "#d14d41", "#8b7ec8", "#879a39", "#4385be", "#d14d41",
            "#4385be", "#da702c", "#3aa99f",
        ],
        [
            "#fffcf0", "#f2f0e5", "#fffef8", "#e6e4d9", "#100f0f", "#6f6e69", "#9f9d96", "#a02f6f",
            "#db83b5", "#66800b", "#ad8301", "#af3029", "#5e409d", "#66800b", "#205ea6", "#af3029",
            "#205ea6", "#bc5215", "#24837b",
        ],
    ),
];

/// A transcription check: every preset's colours are the ones its table
/// in `app.md` §4 gives, and every preset has a table here.
#[test]
fn a_preset_is_its_table() {
    for preset in ThemePreset::ALL {
        let (_, dark, light) = TABLES
            .iter()
            .find(|(listed, ..)| *listed == preset)
            .unwrap_or_else(|| panic!("{preset:?} has no row in TABLES"));
        assert_eq!(&nineteen(&tokens(preset, true)), dark, "{preset:?} dark");
        assert_eq!(&nineteen(&tokens(preset, false)), light, "{preset:?} light");
    }
    assert_eq!(TABLES.len(), ThemePreset::ALL.len(), "a row for no preset");
}

/// The tints are one rule for every preset (`app.md` §4): white 8% or
/// black 6% raised, the accent at 16% or 12%, `ok` and `err` at 12% and
/// 32% or 10% and 28%, black 35% or 20% for the scrim and 45% or 18% for
/// the shadow.
#[test]
fn the_tints_are_one_rule_for_every_preset() {
    for preset in ThemePreset::ALL {
        for dark in [true, false] {
            let theme_tokens = tokens(preset, dark);
            let at = |colour: Colour, alpha: f32| colour.opacity(alpha);
            let (soft, diff, sign, scrim, shadow) = if dark {
                (0.16, 0.12, 0.32, 0.35, 0.45)
            } else {
                (0.12, 0.10, 0.28, 0.20, 0.18)
            };
            let name = format!("{preset:?} {}", if dark { "dark" } else { "light" });
            assert_eq!(theme_tokens.dark, dark, "{name}");
            assert_eq!(
                theme_tokens.accent_soft,
                at(theme_tokens.accent, soft),
                "{name} accent_soft"
            );
            assert_eq!(
                theme_tokens.diff_add,
                at(theme_tokens.ok, diff),
                "{name} diff_add"
            );
            assert_eq!(
                theme_tokens.diff_remove,
                at(theme_tokens.err, diff),
                "{name} diff_remove"
            );
            assert_eq!(
                theme_tokens.sign_add,
                at(theme_tokens.ok, sign),
                "{name} sign_add"
            );
            assert_eq!(
                theme_tokens.sign_remove,
                at(theme_tokens.err, sign),
                "{name} sign_remove"
            );
            let (ink, raised) = if dark {
                (0xffffff, 0.08)
            } else {
                (0x000000, 0.06)
            };
            assert_eq!(
                theme_tokens.raised,
                at(Hex::new(ink).colour(), raised),
                "{name} raised"
            );
            assert_eq!(
                theme_tokens.scrim,
                at(Hex::new(0).colour(), scrim),
                "{name} scrim"
            );
            assert_eq!(
                theme_tokens.shadow,
                at(Hex::new(0).colour(), shadow),
                "{name} shadow"
            );
        }
    }
}

/// The first accent a preset offers is its own, in both modes, and a
/// preset's accents are told apart by name and by colour.
#[test]
fn each_preset_offers_its_own_accent_first() {
    for preset in ThemePreset::ALL {
        let list = accents(preset);
        assert!(!list.is_empty(), "{preset:?} offers no accent");
        let own = |dark: bool| palette(preset, dark).accent;
        assert_eq!(list[0].dark, own(true), "{preset:?} dark");
        assert_eq!(list[0].light, own(false), "{preset:?} light");
        for (at, accent) in list.iter().enumerate() {
            for other in &list[at + 1..] {
                assert_ne!(accent.name, other.name, "{preset:?}");
                assert_ne!(accent.dark, other.dark, "{preset:?} {}", accent.name);
                assert_ne!(accent.light, other.light, "{preset:?} {}", accent.name);
            }
        }
    }
}

/// Each named accent keeps its colour once drawn: chosen by name it is
/// drawn within 3° of its hue, and reads at 4.5:1 on the ground and on a
/// card, stepped when the palette's own value is under that (Latte's
/// blue, pink, peach, teal and green; Flexoki's light cyan and dark blue).
#[test]
fn a_named_accent_keeps_its_hue_once_stepped() {
    use super::super::derive::contrast;
    use super::super::AppearanceLook;
    let hue = |colour: Colour| colour.h * 360.;
    let mut stepped = 0;
    for preset in ThemePreset::ALL {
        for accent in accents(preset) {
            let look = AppearanceLook::of(preset).with_named_accent(accent);
            for (dark, named) in [(true, accent.dark), (false, accent.light)] {
                let tokens = look.tokens(dark);
                let what = format!("{preset:?} {} {dark}", accent.name);
                let gap = (hue(tokens.accent) - hue(named.colour())).abs();
                assert!(gap.min(360. - gap) <= 3.0, "{what}: {gap:.1}°");
                assert!(contrast(tokens.accent, tokens.bg) >= 4.5, "{what} on bg");
                assert!(
                    contrast(tokens.accent, tokens.surface) >= 4.5,
                    "{what} on surface"
                );
                stepped += usize::from(Hex::of(tokens.accent) != named);
                assert_eq!(
                    look.drawn(dark).accent.stepped,
                    Hex::of(tokens.accent) != named
                );
            }
        }
    }
    assert!(
        stepped > 0,
        "some palette accent is under 4.5:1 and is stepped"
    );
}

#[test]
fn a_name_and_a_swatch_stand_for_each_preset() {
    for preset in ThemePreset::ALL {
        assert!(!name(preset).is_empty());
        for dark in [true, false] {
            let (swatch, theme_tokens) = (swatch(preset, dark), tokens(preset, dark));
            assert_eq!(
                (swatch.bg, swatch.text),
                (theme_tokens.bg, theme_tokens.text)
            );
            assert_eq!(swatch.accent, theme_tokens.accent);
        }
    }
    assert_eq!(name(ThemePreset::default()), "Lulu");
}
