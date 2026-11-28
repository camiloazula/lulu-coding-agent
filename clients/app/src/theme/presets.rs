//! The colour presets of the desktop app (`docs/design/app.md` §4): for each,
//! the nineteen colours of a dark set and of a light set, the accents it
//! offers, its name, and the swatch that stands for it in a list.
//!
//! A preset is a [`ThemePreset`] variant (the config's enum) and one [`Entry`]
//! here; adding one is a variant, an entry and its row in [`entry`], and
//! nothing else: every list and every test goes over [`ThemePreset::ALL`].
#![allow(
    clippy::unreadable_literal,
    reason = "each colour reads as `app.md` §4 writes it, `#rrggbb`"
)]

use agent::config::ThemePreset;

use super::{Colour, Hex, Palette, Tokens};

/// What one preset is: its name, its two sets and the accents it offers.
struct Entry {
    /// What the page calls it.
    name: &'static str,
    /// The dark set's colours.
    dark: Palette,
    /// The light set's colours.
    light: Palette,
    /// The accents the page offers; the first is the preset's own.
    accents: &'static [Accent],
}

/// A named accent a preset offers: one colour for each mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accent {
    /// What the page calls it.
    pub name: &'static str,
    /// Its colour in the dark set.
    pub dark: Hex,
    /// Its colour in the light set.
    pub light: Hex,
}

/// What stands for a preset in a list: its ground, its text and its accent,
/// in one mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Swatch {
    /// The window's ground.
    pub bg: Colour,
    /// The main text.
    pub text: Colour,
    /// The accent.
    pub accent: Colour,
}

/// `value` as `#rrggbb`, so a table reads as `app.md` §4 writes it.
const fn h(value: u32) -> Hex {
    Hex::new(value)
}

/// Lulu's own colours: `app.md` §4's table, the Dark and Light columns.
const LULU: Entry = Entry {
    name: "Lulu",
    dark: Palette {
        bg: h(0x161719),
        sunk: h(0x111214),
        surface: h(0x1c1d20),
        line: h(0x26282c),
        text: h(0xe3e4e6),
        muted: h(0x8a8d93),
        hint: h(0x5f626a),
        accent: h(0xff7033),
        glint: h(0xffc6a8),
        ok: h(0x8fc26b),
        warn: h(0xe0b24a),
        err: h(0xff5c5c),
        ahead: h(0xa78bfa),
        mode_manual: h(0xb5d46a),
        mode_auto: h(0x5b9cff),
        mode_bypass: h(0xff5c5c),
        tag_path: h(0x86aaf5),
        chip_image: h(0xf2c4a2),
        chip_paste: h(0x7fcfc8),
    },
    light: Palette {
        bg: h(0xfafafa),
        sunk: h(0xf2f2f3),
        surface: h(0xffffff),
        line: h(0xe0e0e3),
        text: h(0x2a2b2e),
        muted: h(0x717379),
        hint: h(0x9a9ca3),
        accent: h(0xb63c0a),
        glint: h(0xf2905e),
        ok: h(0x3f8f2f),
        warn: h(0xa66f00),
        err: h(0xd92d20),
        ahead: h(0x7c3aed),
        mode_manual: h(0x5e7f12),
        mode_auto: h(0x2563eb),
        mode_bypass: h(0xd92d20),
        tag_path: h(0x1e4ed0),
        chip_image: h(0x7a3514),
        chip_paste: h(0x146e68),
    },
    accents: &[
        Accent {
            name: "Orange",
            dark: h(0xff7033),
            light: h(0xb63c0a),
        },
        Accent {
            name: "Blue",
            dark: h(0x5b9cff),
            light: h(0x2563eb),
        },
        Accent {
            name: "Violet",
            dark: h(0xa78bfa),
            light: h(0x7c3aed),
        },
        Accent {
            name: "Teal",
            dark: h(0x7fcfc8),
            light: h(0x146e68),
        },
    ],
};

/// The entry of `preset`: the one match a new preset adds an arm to.
fn entry(preset: ThemePreset) -> &'static Entry {
    match preset {
        ThemePreset::Lulu => &LULU,
    }
}

/// The nineteen colours of `preset` in one mode.
#[must_use]
pub fn palette(preset: ThemePreset, dark: bool) -> Palette {
    let entry = entry(preset);
    if dark {
        entry.dark
    } else {
        entry.light
    }
}

/// The token set of `preset` in one mode: its palette, and the tints every
/// preset gets by the same rule ([`Tokens::made`]).
#[must_use]
pub fn tokens(preset: ThemePreset, dark: bool) -> Tokens {
    Tokens::made(dark, &palette(preset, dark))
}

/// What the page calls `preset`.
#[must_use]
pub fn name(preset: ThemePreset) -> &'static str {
    entry(preset).name
}

/// The accents `preset` offers; the first is its own.
#[must_use]
pub fn accents(preset: ThemePreset) -> &'static [Accent] {
    entry(preset).accents
}

/// What stands for `preset` in a list, in one mode.
#[must_use]
pub fn swatch(preset: ThemePreset, dark: bool) -> Swatch {
    let palette = palette(preset, dark);
    Swatch {
        bg: palette.bg.colour(),
        text: palette.text.colour(),
        accent: palette.accent.colour(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::hex;
    use super::*;

    /// A preset's palette in the order of [`Palette`]'s fields, as `#rrggbb`.
    fn nineteen(t: &Tokens) -> [String; 19] {
        [
            t.bg,
            t.sunk,
            t.surface,
            t.line,
            t.text,
            t.muted,
            t.hint,
            t.accent,
            t.glint,
            t.ok,
            t.warn,
            t.err,
            t.ahead,
            t.mode_manual,
            t.mode_auto,
            t.mode_bypass,
            t.tag_path,
            t.chip_image,
            t.chip_paste,
        ]
        .map(hex)
    }

    /// Each preset's colours as `app.md` §4 writes them, dark then light, in
    /// the order `bg sunk surface line text muted hint accent glint ok warn
    /// err ahead mode_manual mode_auto mode_bypass tag_path chip_image
    /// chip_paste`. A new preset is one more row here.
    const TABLES: &[(ThemePreset, [&str; 19], [&str; 19])] = &[(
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
    )];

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
                let t = tokens(preset, dark);
                let at = |colour: Colour, alpha: f32| colour.opacity(alpha);
                let (soft, diff, sign, scrim, shadow) = if dark {
                    (0.16, 0.12, 0.32, 0.35, 0.45)
                } else {
                    (0.12, 0.10, 0.28, 0.20, 0.18)
                };
                let name = format!("{preset:?} {}", if dark { "dark" } else { "light" });
                assert_eq!(t.dark, dark, "{name}");
                assert_eq!(t.accent_soft, at(t.accent, soft), "{name} accent_soft");
                assert_eq!(t.diff_add, at(t.ok, diff), "{name} diff_add");
                assert_eq!(t.diff_remove, at(t.err, diff), "{name} diff_remove");
                assert_eq!(t.sign_add, at(t.ok, sign), "{name} sign_add");
                assert_eq!(t.sign_remove, at(t.err, sign), "{name} sign_remove");
                let (ink, raised) = if dark {
                    (0xffffff, 0.08)
                } else {
                    (0x000000, 0.06)
                };
                assert_eq!(
                    t.raised,
                    at(Hex::new(ink).colour(), raised),
                    "{name} raised"
                );
                assert_eq!(t.scrim, at(Hex::new(0).colour(), scrim), "{name} scrim");
                assert_eq!(t.shadow, at(Hex::new(0).colour(), shadow), "{name} shadow");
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

    #[test]
    fn a_name_and_a_swatch_stand_for_each_preset() {
        for preset in ThemePreset::ALL {
            assert!(!name(preset).is_empty());
            for dark in [true, false] {
                let (swatch, t) = (swatch(preset, dark), tokens(preset, dark));
                assert_eq!((swatch.bg, swatch.text), (t.bg, t.text));
                assert_eq!(swatch.accent, t.accent);
            }
        }
        assert_eq!(name(ThemePreset::default()), "Lulu");
    }
}
