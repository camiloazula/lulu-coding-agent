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
const fn hex(value: u32) -> Hex {
    Hex::new(value)
}

/// Lulu's own colours: `app.md` §4's table, the Dark and Light columns.
const LULU: PresetEntry = PresetEntry {
    name: "Lulu",
    dark: ModeColours {
        bg: hex(brand_colours::INK),
        sunk: hex(0x111214),
        surface: hex(0x1c1d20),
        line: hex(0x26282c),
        text: hex(0xe3e4e6),
        muted: hex(0x8a8d93),
        hint: hex(0x5f626a),
        accent: hex(brand_colours::ORANGE),
        glint: hex(0xffc6a8),
        ok: hex(0x8fc26b),
        warn: hex(0xe0b24a),
        err: hex(0xff5c5c),
        ahead: hex(0xa78bfa),
        mode_manual: hex(0xb5d46a),
        mode_auto: hex(0x5b9cff),
        mode_bypass: hex(0xff5c5c),
        tag_path: hex(0x86aaf5),
        chip_image: hex(0xf2c4a2),
        chip_paste: hex(0x7fcfc8),
    },
    light: ModeColours {
        bg: hex(0xfafafa),
        sunk: hex(0xf2f2f3),
        surface: hex(0xffffff),
        line: hex(0xe0e0e3),
        text: hex(0x2a2b2e),
        muted: hex(0x717379),
        hint: hex(0x9a9ca3),
        accent: hex(0xb63c0a),
        glint: hex(0xf2905e),
        ok: hex(0x3f8f2f),
        warn: hex(0xa66f00),
        err: hex(0xd92d20),
        ahead: hex(0x7c3aed),
        mode_manual: hex(0x5e7f12),
        mode_auto: hex(0x2563eb),
        mode_bypass: hex(0xd92d20),
        tag_path: hex(0x1e4ed0),
        chip_image: hex(0x7a3514),
        chip_paste: hex(0x146e68),
    },
    accents: &[
        Accent {
            name: "Orange",
            dark: hex(brand_colours::ORANGE),
            light: hex(0xb63c0a),
        },
        Accent {
            name: "Blue",
            dark: hex(0x5b9cff),
            light: hex(0x2563eb),
        },
        Accent {
            name: "Violet",
            dark: hex(0xa78bfa),
            light: hex(0x7c3aed),
        },
        Accent {
            name: "Teal",
            dark: hex(0x7fcfc8),
            light: hex(0x146e68),
        },
    ],
};

/// Tokyo Night's colours (`app.md` §4): the Tokyo Night and Tokyo Night Light
/// themes, the mapping of §1.3.
const TOKYO_NIGHT: PresetEntry = PresetEntry {
    name: "Tokyo Night",
    dark: ModeColours {
        bg: hex(0x1a1b26),
        sunk: hex(0x16161e),
        surface: hex(0x202330),
        line: hex(0x2b2b3b),
        text: hex(0xc0caf5),
        muted: hex(0x9aa5ce),
        hint: hex(0x565f89),
        accent: hex(0x7aa2f7),
        glint: hex(0xdde7fd),
        ok: hex(0x9ece6a),
        warn: hex(0xe0af68),
        err: hex(0xf7768e),
        ahead: hex(0xbb9af7),
        mode_manual: hex(0x9ece6a),
        mode_auto: hex(0x7dcfff),
        mode_bypass: hex(0xf7768e),
        tag_path: hex(0x7dcfff),
        chip_image: hex(0xff9e64),
        chip_paste: hex(0x73daca),
    },
    light: ModeColours {
        bg: hex(0xe6e7ed),
        sunk: hex(0xd6d8df),
        surface: hex(0xf3f3f6),
        line: hex(0xc1c2c7),
        text: hex(0x343b58),
        muted: hex(0x4a5272),
        hint: hex(0x868891),
        accent: hex(0x2959aa),
        glint: hex(0x81a5e1),
        ok: hex(0x385f0d),
        warn: hex(0x8f5e15),
        err: hex(0x8c4351),
        ahead: hex(0x5a3e8e),
        mode_manual: hex(0x385f0d),
        mode_auto: hex(0x0f4b6e),
        mode_bypass: hex(0x8c4351),
        tag_path: hex(0x0f4b6e),
        chip_image: hex(0x965027),
        chip_paste: hex(0x33635c),
    },
    accents: &[
        Accent {
            name: "Blue",
            dark: hex(0x7aa2f7),
            light: hex(0x2959aa),
        },
        Accent {
            name: "Purple",
            dark: hex(0xbb9af7),
            light: hex(0x5a3e8e),
        },
        Accent {
            name: "Cyan",
            dark: hex(0x7dcfff),
            light: hex(0x0f4b6e),
        },
        Accent {
            name: "Teal",
            dark: hex(0x73daca),
            light: hex(0x33635c),
        },
        Accent {
            name: "Orange",
            dark: hex(0xff9e64),
            light: hex(0x965027),
        },
        Accent {
            name: "Green",
            dark: hex(0x9ece6a),
            light: hex(0x385f0d),
        },
    ],
};

/// Catppuccin's colours (`app.md` §4): Mocha and Latte, the mapping of §1.3.
/// Latte's green, yellow and peach are stepped to 3:1 on `base`, as the plan
/// marks them.
const CATPPUCCIN: PresetEntry = PresetEntry {
    name: "Catppuccin",
    dark: ModeColours {
        bg: hex(0x1e1e2e),
        sunk: hex(0x181825),
        surface: hex(0x313244),
        line: hex(0x45475a),
        text: hex(0xcdd6f4),
        muted: hex(0xa6adc8),
        hint: hex(0x6c7086),
        accent: hex(0xcba6f7),
        glint: hex(0xecdefc),
        ok: hex(0xa6e3a1),
        warn: hex(0xf9e2af),
        err: hex(0xf38ba8),
        ahead: hex(0xcba6f7),
        mode_manual: hex(0xa6e3a1),
        mode_auto: hex(0x89b4fa),
        mode_bypass: hex(0xf38ba8),
        tag_path: hex(0x89b4fa),
        chip_image: hex(0xfab387),
        chip_paste: hex(0x94e2d5),
    },
    light: ModeColours {
        bg: hex(0xeff1f5),
        sunk: hex(0xe6e9ef),
        surface: hex(0xf7f8fa),
        line: hex(0xccd0da),
        text: hex(0x4c4f69),
        muted: hex(0x5c5f77),
        hint: hex(0x8c8fa1),
        accent: hex(0x8839ef),
        glint: hex(0xd7bdfa),
        ok: hex(0x3f9e2a),
        warn: hex(0xc27b19),
        err: hex(0xd20f39),
        ahead: hex(0x8839ef),
        mode_manual: hex(0x3f9e2a),
        mode_auto: hex(0x1e66f5),
        mode_bypass: hex(0xd20f39),
        tag_path: hex(0x1e66f5),
        chip_image: hex(0xf15901),
        chip_paste: hex(0x179299),
    },
    accents: &[
        Accent {
            name: "Mauve",
            dark: hex(0xcba6f7),
            light: hex(0x8839ef),
        },
        Accent {
            name: "Blue",
            dark: hex(0x89b4fa),
            light: hex(0x1e66f5),
        },
        Accent {
            name: "Pink",
            dark: hex(0xf5c2e7),
            light: hex(0xea76cb),
        },
        Accent {
            name: "Peach",
            dark: hex(0xfab387),
            light: hex(0xfe640b),
        },
        Accent {
            name: "Teal",
            dark: hex(0x94e2d5),
            light: hex(0x179299),
        },
        Accent {
            name: "Green",
            dark: hex(0xa6e3a1),
            light: hex(0x40a02b),
        },
    ],
};

/// Flexoki's colours (`app.md` §4): Dark and Light, the mapping of §1.3.
/// Magenta is the accent because no role uses it.
const FLEXOKI: PresetEntry = PresetEntry {
    name: "Flexoki",
    dark: ModeColours {
        bg: hex(0x100f0f),
        sunk: hex(0x0c0c0c),
        surface: hex(0x1c1b1a),
        line: hex(0x282726),
        text: hex(0xcecdc3),
        muted: hex(0x878580),
        hint: hex(0x575653),
        accent: hex(0xce5d97),
        glint: hex(0xe9b7d1),
        ok: hex(0x879a39),
        warn: hex(0xd0a215),
        err: hex(0xd14d41),
        ahead: hex(0x8b7ec8),
        mode_manual: hex(0x879a39),
        mode_auto: hex(0x4385be),
        mode_bypass: hex(0xd14d41),
        tag_path: hex(0x4385be),
        chip_image: hex(0xda702c),
        chip_paste: hex(0x3aa99f),
    },
    light: ModeColours {
        bg: hex(0xfffcf0),
        sunk: hex(0xf2f0e5),
        surface: hex(0xfffef8),
        line: hex(0xe6e4d9),
        text: hex(0x100f0f),
        muted: hex(0x6f6e69),
        hint: hex(0x9f9d96),
        accent: hex(0xa02f6f),
        glint: hex(0xdb83b5),
        ok: hex(0x66800b),
        warn: hex(0xad8301),
        err: hex(0xaf3029),
        ahead: hex(0x5e409d),
        mode_manual: hex(0x66800b),
        mode_auto: hex(0x205ea6),
        mode_bypass: hex(0xaf3029),
        tag_path: hex(0x205ea6),
        chip_image: hex(0xbc5215),
        chip_paste: hex(0x24837b),
    },
    accents: &[
        Accent {
            name: "Magenta",
            dark: hex(0xce5d97),
            light: hex(0xa02f6f),
        },
        Accent {
            name: "Purple",
            dark: hex(0x8b7ec8),
            light: hex(0x5e409d),
        },
        Accent {
            name: "Orange",
            dark: hex(0xda702c),
            light: hex(0xbc5215),
        },
        Accent {
            name: "Cyan",
            dark: hex(0x3aa99f),
            light: hex(0x24837b),
        },
        Accent {
            name: "Blue",
            dark: hex(0x4385be),
            light: hex(0x205ea6),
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
