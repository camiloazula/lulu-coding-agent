//! The colour presets of the desktop app (`docs/design/app.md` §4): for each,
//! the nineteen colours of a dark set and of a light set, the accents it
//! offers, its name, and the swatch that stands for it in a list.
//!
//! A preset is a [`ThemePreset`] variant (the config's enum) and one [`PresetEntry`]
//! here; adding one is a variant, an entry and its row in [`entry`], and
//! nothing else: every list and every test goes over [`ThemePreset::ALL`].
#![expect(
    clippy::unreadable_literal,
    reason = "each colour reads as `app.md` §4 writes it, `#rrggbb`"
)]

use agent::config::ThemePreset;

use super::{brand_colours, Colour, Hex, ModeColours, Tokens};

/// What one preset is: its name, its two sets and the accents it offers.
struct PresetEntry {
    /// What the page calls it.
    name: &'static str,
    /// The dark set's colours.
    dark: ModeColours,
    /// The light set's colours.
    light: ModeColours,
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
const LULU: PresetEntry = PresetEntry {
    name: "Lulu",
    dark: ModeColours {
        bg: h(brand_colours::INK),
        sunk: h(0x111214),
        surface: h(0x1c1d20),
        line: h(0x26282c),
        text: h(0xe3e4e6),
        muted: h(0x8a8d93),
        hint: h(0x5f626a),
        accent: h(brand_colours::ORANGE),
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
    light: ModeColours {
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
            dark: h(brand_colours::ORANGE),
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
const TOKYO_NIGHT: PresetEntry = PresetEntry {
    name: "Tokyo Night",
    dark: ModeColours {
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
    light: ModeColours {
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
const CATPPUCCIN: PresetEntry = PresetEntry {
    name: "Catppuccin",
    dark: ModeColours {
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
    light: ModeColours {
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
const FLEXOKI: PresetEntry = PresetEntry {
    name: "Flexoki",
    dark: ModeColours {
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
    light: ModeColours {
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
fn entry(preset: ThemePreset) -> &'static PresetEntry {
    match preset {
        ThemePreset::Lulu => &LULU,
        ThemePreset::TokyoNight => &TOKYO_NIGHT,
        ThemePreset::Catppuccin => &CATPPUCCIN,
        ThemePreset::Flexoki => &FLEXOKI,
    }
}

/// The nineteen colours of `preset` in one mode.
#[must_use]
pub fn palette(preset: ThemePreset, dark: bool) -> ModeColours {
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
mod tests;
