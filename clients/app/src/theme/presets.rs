//! The colour presets of the desktop app (`docs/design/app.md` §4): for each,
//! the nineteen colours of a dark set and of a light set, the accents it
//! offers, its name, and the swatch that stands for it in a list.
//!
//! A preset is a [`ThemePreset`] variant (the config's enum) and one [`Entry`]
//! here; adding one is a variant, an entry and its row in [`entry`], and
//! nothing else: every list and every test goes over [`ThemePreset::ALL`].
#![expect(
    clippy::unreadable_literal,
    reason = "each colour reads as `app.md` §4 writes it, `#rrggbb`"
)]

use agent::config::ThemePreset;

use super::{brand, Colour, Hex, Palette, Tokens};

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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
const fn h(value: u32) -> Hex {
    Hex::new(value)
}

/// Lulu's own colours: `app.md` §4's table, the Dark and Light columns.
const LULU: Entry = Entry {
    name: "Lulu",
    dark: Palette {
        bg: h(brand::INK),
        sunk: h(0x111214),
        surface: h(0x1c1d20),
        line: h(0x26282c),
        text: h(0xe3e4e6),
        muted: h(0x8a8d93),
        hint: h(0x5f626a),
        accent: h(brand::ORANGE),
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
            dark: h(brand::ORANGE),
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

/// Tokyo Night's colours (`app.md` §4): the Tokyo Night and Tokyo Night Light
/// themes, the mapping of §1.3.
const TOKYO_NIGHT: Entry = Entry {
    name: "Tokyo Night",
    dark: Palette {
        bg: h(0x1a1b26),
        sunk: h(0x16161e),
        surface: h(0x202330),
        line: h(0x2b2b3b),
        text: h(0xc0caf5),
        muted: h(0x9aa5ce),
        hint: h(0x565f89),
        accent: h(0x7aa2f7),
        glint: h(0xdde7fd),
        ok: h(0x9ece6a),
        warn: h(0xe0af68),
        err: h(0xf7768e),
        ahead: h(0xbb9af7),
        mode_manual: h(0x9ece6a),
        mode_auto: h(0x7dcfff),
        mode_bypass: h(0xf7768e),
        tag_path: h(0x7dcfff),
        chip_image: h(0xff9e64),
        chip_paste: h(0x73daca),
    },
    light: Palette {
        bg: h(0xe6e7ed),
        sunk: h(0xd6d8df),
        surface: h(0xf3f3f6),
        line: h(0xc1c2c7),
        text: h(0x343b58),
        muted: h(0x4a5272),
        hint: h(0x868891),
        accent: h(0x2959aa),
        glint: h(0x81a5e1),
        ok: h(0x385f0d),
        warn: h(0x8f5e15),
        err: h(0x8c4351),
        ahead: h(0x5a3e8e),
        mode_manual: h(0x385f0d),
        mode_auto: h(0x0f4b6e),
        mode_bypass: h(0x8c4351),
        tag_path: h(0x0f4b6e),
        chip_image: h(0x965027),
        chip_paste: h(0x33635c),
    },
    accents: &[
        Accent {
            name: "Blue",
            dark: h(0x7aa2f7),
            light: h(0x2959aa),
        },
        Accent {
            name: "Purple",
            dark: h(0xbb9af7),
            light: h(0x5a3e8e),
        },
        Accent {
            name: "Cyan",
            dark: h(0x7dcfff),
            light: h(0x0f4b6e),
        },
        Accent {
            name: "Teal",
            dark: h(0x73daca),
            light: h(0x33635c),
        },
        Accent {
            name: "Orange",
            dark: h(0xff9e64),
            light: h(0x965027),
        },
        Accent {
            name: "Green",
            dark: h(0x9ece6a),
            light: h(0x385f0d),
        },
    ],
};

/// Catppuccin's colours (`app.md` §4): Mocha and Latte, the mapping of §1.3.
/// Latte's green, yellow and peach are stepped to 3:1 on `base`, as the plan
/// marks them.
const CATPPUCCIN: Entry = Entry {
    name: "Catppuccin",
    dark: Palette {
        bg: h(0x1e1e2e),
        sunk: h(0x181825),
        surface: h(0x313244),
        line: h(0x45475a),
        text: h(0xcdd6f4),
        muted: h(0xa6adc8),
        hint: h(0x6c7086),
        accent: h(0xcba6f7),
        glint: h(0xecdefc),
        ok: h(0xa6e3a1),
        warn: h(0xf9e2af),
        err: h(0xf38ba8),
        ahead: h(0xcba6f7),
        mode_manual: h(0xa6e3a1),
        mode_auto: h(0x89b4fa),
        mode_bypass: h(0xf38ba8),
        tag_path: h(0x89b4fa),
        chip_image: h(0xfab387),
        chip_paste: h(0x94e2d5),
    },
    light: Palette {
        bg: h(0xeff1f5),
        sunk: h(0xe6e9ef),
        surface: h(0xf7f8fa),
        line: h(0xccd0da),
        text: h(0x4c4f69),
        muted: h(0x5c5f77),
        hint: h(0x8c8fa1),
        accent: h(0x8839ef),
        glint: h(0xd7bdfa),
        ok: h(0x3f9e2a),
        warn: h(0xc27b19),
        err: h(0xd20f39),
        ahead: h(0x8839ef),
        mode_manual: h(0x3f9e2a),
        mode_auto: h(0x1e66f5),
        mode_bypass: h(0xd20f39),
        tag_path: h(0x1e66f5),
        chip_image: h(0xf15901),
        chip_paste: h(0x179299),
    },
    accents: &[
        Accent {
            name: "Mauve",
            dark: h(0xcba6f7),
            light: h(0x8839ef),
        },
        Accent {
            name: "Blue",
            dark: h(0x89b4fa),
            light: h(0x1e66f5),
        },
        Accent {
            name: "Pink",
            dark: h(0xf5c2e7),
            light: h(0xea76cb),
        },
        Accent {
            name: "Peach",
            dark: h(0xfab387),
            light: h(0xfe640b),
        },
        Accent {
            name: "Teal",
            dark: h(0x94e2d5),
            light: h(0x179299),
        },
        Accent {
            name: "Green",
            dark: h(0xa6e3a1),
            light: h(0x40a02b),
        },
    ],
};

/// Flexoki's colours (`app.md` §4): Dark and Light, the mapping of §1.3.
/// Magenta is the accent because no role uses it.
const FLEXOKI: Entry = Entry {
    name: "Flexoki",
    dark: Palette {
        bg: h(0x100f0f),
        sunk: h(0x0c0c0c),
        surface: h(0x1c1b1a),
        line: h(0x282726),
        text: h(0xcecdc3),
        muted: h(0x878580),
        hint: h(0x575653),
        accent: h(0xce5d97),
        glint: h(0xe9b7d1),
        ok: h(0x879a39),
        warn: h(0xd0a215),
        err: h(0xd14d41),
        ahead: h(0x8b7ec8),
        mode_manual: h(0x879a39),
        mode_auto: h(0x4385be),
        mode_bypass: h(0xd14d41),
        tag_path: h(0x4385be),
        chip_image: h(0xda702c),
        chip_paste: h(0x3aa99f),
    },
    light: Palette {
        bg: h(0xfffcf0),
        sunk: h(0xf2f0e5),
        surface: h(0xfffef8),
        line: h(0xe6e4d9),
        text: h(0x100f0f),
        muted: h(0x6f6e69),
        hint: h(0x9f9d96),
        accent: h(0xa02f6f),
        glint: h(0xdb83b5),
        ok: h(0x66800b),
        warn: h(0xad8301),
        err: h(0xaf3029),
        ahead: h(0x5e409d),
        mode_manual: h(0x66800b),
        mode_auto: h(0x205ea6),
        mode_bypass: h(0xaf3029),
        tag_path: h(0x205ea6),
        chip_image: h(0xbc5215),
        chip_paste: h(0x24837b),
    },
    accents: &[
        Accent {
            name: "Magenta",
            dark: h(0xce5d97),
            light: h(0xa02f6f),
        },
        Accent {
            name: "Purple",
            dark: h(0x8b7ec8),
            light: h(0x5e409d),
        },
        Accent {
            name: "Orange",
            dark: h(0xda702c),
            light: h(0xbc5215),
        },
        Accent {
            name: "Cyan",
            dark: h(0x3aa99f),
            light: h(0x24837b),
        },
        Accent {
            name: "Blue",
            dark: h(0x4385be),
            light: h(0x205ea6),
        },
    ],
};

/// The entry of `preset`: the one match a new preset adds an arm to.
fn entry(preset: ThemePreset) -> &'static Entry {
    match preset {
        ThemePreset::Lulu => &LULU,
        ThemePreset::TokyoNight => &TOKYO_NIGHT,
        ThemePreset::Catppuccin => &CATPPUCCIN,
        ThemePreset::Flexoki => &FLEXOKI,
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
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
    const TABLES: &[(ThemePreset, [&str; 19], [&str; 19])] = &[
        (
            ThemePreset::Lulu,
            [
                "#161719", "#111214", "#1c1d20", "#26282c", "#e3e4e6", "#8a8d93", "#5f626a",
                "#ff7033", "#ffc6a8", "#8fc26b", "#e0b24a", "#ff5c5c", "#a78bfa", "#b5d46a",
                "#5b9cff", "#ff5c5c", "#86aaf5", "#f2c4a2", "#7fcfc8",
            ],
            [
                "#fafafa", "#f2f2f3", "#ffffff", "#e0e0e3", "#2a2b2e", "#717379", "#9a9ca3",
                "#b63c0a", "#f2905e", "#3f8f2f", "#a66f00", "#d92d20", "#7c3aed", "#5e7f12",
                "#2563eb", "#d92d20", "#1e4ed0", "#7a3514", "#146e68",
            ],
        ),
        (
            ThemePreset::TokyoNight,
            [
                "#1a1b26", "#16161e", "#202330", "#2b2b3b", "#c0caf5", "#9aa5ce", "#565f89",
                "#7aa2f7", "#dde7fd", "#9ece6a", "#e0af68", "#f7768e", "#bb9af7", "#9ece6a",
                "#7dcfff", "#f7768e", "#7dcfff", "#ff9e64", "#73daca",
            ],
            [
                "#e6e7ed", "#d6d8df", "#f3f3f6", "#c1c2c7", "#343b58", "#4a5272", "#868891",
                "#2959aa", "#81a5e1", "#385f0d", "#8f5e15", "#8c4351", "#5a3e8e", "#385f0d",
                "#0f4b6e", "#8c4351", "#0f4b6e", "#965027", "#33635c",
            ],
        ),
        (
            ThemePreset::Catppuccin,
            [
                "#1e1e2e", "#181825", "#313244", "#45475a", "#cdd6f4", "#a6adc8", "#6c7086",
                "#cba6f7", "#ecdefc", "#a6e3a1", "#f9e2af", "#f38ba8", "#cba6f7", "#a6e3a1",
                "#89b4fa", "#f38ba8", "#89b4fa", "#fab387", "#94e2d5",
            ],
            [
                "#eff1f5", "#e6e9ef", "#f7f8fa", "#ccd0da", "#4c4f69", "#5c5f77", "#8c8fa1",
                "#8839ef", "#d7bdfa", "#3f9e2a", "#c27b19", "#d20f39", "#8839ef", "#3f9e2a",
                "#1e66f5", "#d20f39", "#1e66f5", "#f15901", "#179299",
            ],
        ),
        (
            ThemePreset::Flexoki,
            [
                "#100f0f", "#0c0c0c", "#1c1b1a", "#282726", "#cecdc3", "#878580", "#575653",
                "#ce5d97", "#e9b7d1", "#879a39", "#d0a215", "#d14d41", "#8b7ec8", "#879a39",
                "#4385be", "#d14d41", "#4385be", "#da702c", "#3aa99f",
            ],
            [
                "#fffcf0", "#f2f0e5", "#fffef8", "#e6e4d9", "#100f0f", "#6f6e69", "#9f9d96",
                "#a02f6f", "#db83b5", "#66800b", "#ad8301", "#af3029", "#5e409d", "#66800b",
                "#205ea6", "#af3029", "#205ea6", "#bc5215", "#24837b",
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

    /// Each named accent keeps its colour once drawn: chosen by name it is
    /// drawn within 3° of its hue, and reads at 4.5:1 on the ground and on a
    /// card, stepped when the palette's own value is under that (Latte's
    /// blue, pink, peach, teal and green; Flexoki's light cyan and dark blue).
    #[test]
    fn a_named_accent_keeps_its_hue_once_stepped() {
        use super::super::derive::contrast;
        use super::super::Look;
        let hue = |colour: Colour| colour.h * 360.;
        let mut stepped = 0;
        for preset in ThemePreset::ALL {
            for accent in accents(preset) {
                let look = Look::of(preset).with_named_accent(accent);
                for (dark, named) in [(true, accent.dark), (false, accent.light)] {
                    let t = look.tokens(dark);
                    let what = format!("{preset:?} {} {dark}", accent.name);
                    let gap = (hue(t.accent) - hue(named.colour())).abs();
                    assert!(gap.min(360. - gap) <= 3.0, "{what}: {gap:.1}°");
                    assert!(contrast(t.accent, t.bg) >= 4.5, "{what} on bg");
                    assert!(contrast(t.accent, t.surface) >= 4.5, "{what} on surface");
                    stepped += usize::from(Hex::of(t.accent) != named);
                    assert_eq!(look.drawn(dark).accent.stepped, Hex::of(t.accent) != named);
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
                let (swatch, t) = (swatch(preset, dark), tokens(preset, dark));
                assert_eq!((swatch.bg, swatch.text), (t.bg, t.text));
                assert_eq!(swatch.accent, t.accent);
            }
        }
        assert_eq!(name(ThemePreset::default()), "Lulu");
    }
}
