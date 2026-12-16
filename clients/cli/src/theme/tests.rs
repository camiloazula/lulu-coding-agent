use std::path::{Path, PathBuf};

use agent::config::DiffPalette;

use super::colours::swatch;
use super::{theme, with_theme, Background, Depth, Theme, Token};
use crate::source_scan::{is_test_file, production_lines, rust_files};

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Lulu orange stays the accent (design spec §4), whatever the diff palette.
#[test]
fn the_accent_is_lulu_orange() {
    for (mode, rgb) in [
        (Background::Dark, [0xFF, 0x70, 0x33]),
        (Background::Light, [0xB6, 0x3C, 0x0A]),
    ] {
        for diffs in [DiffPalette::Standard, DiffPalette::ColourBlindSafe] {
            assert_eq!(swatch(mode, diffs, Token::Accent).rgb, rgb, "{mode:?}");
        }
    }
}

/// Every `.rs` file under the workspace's source folders.
/// The colours ratatui names: a terminal's palette, not lulu's (§4).
const NAMED: [&str; 16] = [
    "Black",
    "Red",
    "Green",
    "Yellow",
    "Blue",
    "Magenta",
    "Cyan",
    "Gray",
    "DarkGray",
    "LightRed",
    "LightGreen",
    "LightYellow",
    "LightBlue",
    "LightMagenta",
    "LightCyan",
    "White",
];

/// Whether a line of code makes a colour of its own: a 24-bit or indexed
/// one, or a named one. `Color::Reset` (the terminal's own) is not one.
fn constructs_a_colour(code: &str) -> bool {
    if code.contains("Color::Rgb(") || code.contains("Color::Indexed(") {
        return true;
    }
    NAMED.iter().any(|name| {
        let named = format!("Color::{name}");
        code.match_indices(&named).any(|(at, _)| {
            !code[at + named.len()..].starts_with(|ch: char| ch.is_alphanumeric() || ch == '_')
        })
    })
}

/// The scan is tried on lines, not the tree: each way to make a colour is
/// caught, and the terminal's own colour and a longer name are not.
#[test]
fn the_colour_scan_sees_each_way_to_make_one() {
    for planted in [
        "let s = Style::default().fg(Color::Red);",
        "Color::Rgb(255, 0, 0)",
        "Color::Indexed(9)",
        "match c { Color::LightCyan => 1 }",
    ] {
        assert!(constructs_a_colour(planted), "{planted}");
    }
    for fine in [
        "Style::default().bg(Color::Reset)",
        "Color::RedAlert",
        "theme().err",
    ] {
        assert!(!constructs_a_colour(fine), "{fine}");
    }
}

/// Never `DIM`, blink or reverse video (§4): no production style asks for
/// one. Strikethrough is allowed, for `~~text~~`. The terminal backend and
/// the screenshot rasteriser translate every modifier ratatui has; they
/// set none.
#[test]
fn no_style_dims_blinks_or_reverses() {
    let cli = repository().join("clients/cli/src");
    let translators = [
        cli.join("runtime/terminal/style.rs"),
        cli.join("tui/screenshots/raster.rs"),
    ];
    let banned = [
        "Modifier::DIM",
        "Modifier::SLOW_BLINK",
        "Modifier::RAPID_BLINK",
        "Modifier::REVERSED",
    ];
    let mut files = Vec::new();
    rust_files(&cli, &mut files);
    let offenders: Vec<String> = files
        .iter()
        .filter(|path| {
            !translators.contains(path) && !is_test_file(path.strip_prefix(&cli).unwrap())
        })
        .flat_map(|path| {
            let source = std::fs::read_to_string(path).unwrap();
            production_lines(&source)
                .into_iter()
                .filter(|(_, line)| banned.iter().any(|modifier| line.contains(modifier)))
                .map(|(at, line)| format!("{}:{at}: {}", path.display(), line.trim()))
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(
        offenders.is_empty(),
        "never DIM, blink or reverse:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn no_colour_is_constructed_outside_the_theme_module() {
    let root = repository();
    let cli = root.join("clients/cli/src");
    // The theme, the screenshot rasteriser, and tests (as `production_lines`
    // leaves out inline test modules).
    let allowed = |path: &Path| {
        path.starts_with(cli.join("theme"))
            || path == cli.join("tui/screenshots/raster.rs")
            || is_test_file(path.strip_prefix(&root).unwrap())
    };
    let mut files = Vec::new();
    for folder in ["clients", "sdk", "capabilities", "examples"] {
        rust_files(&root.join(folder), &mut files);
    }
    assert!(files
        .iter()
        .any(|path| path.ends_with("turn/diff_render.rs")));
    let offenders: Vec<String> = files
        .iter()
        .filter(|path| !allowed(path))
        .flat_map(|path| {
            let source = std::fs::read_to_string(path).unwrap();
            production_lines(&source)
                .into_iter()
                .filter(|(_, line)| constructs_a_colour(line))
                .map(|(at, line)| format!("{}:{at}: {}", path.display(), line.trim()))
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(
        offenders.is_empty(),
        "colours come from the theme (crate::theme), not literals:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn a_test_can_draw_with_another_theme_and_gets_the_default_back() {
    let light = Theme::new(Background::Light, Depth::TrueColor, DiffPalette::Standard);
    let inside = with_theme(light, theme);
    assert_eq!(inside, light);
    assert_eq!(theme(), Theme::default());
}

/// The permission modes' own colours (design spec §4): green, blue and red,
/// at every depth, and nothing under `NO_COLOR` (the glyph and the word
/// still tell the modes apart).
#[test]
fn each_mode_token_has_its_value_at_every_depth() {
    use ratatui::style::Color;
    let table = [
        (Background::Dark, Token::ModeManual, [0xB5, 0xD4, 0x6A], 149),
        (Background::Dark, Token::ModeAuto, [0x5B, 0x9C, 0xFF], 75),
        (Background::Dark, Token::ModeBypass, [0xFF, 0x5C, 0x5C], 203),
        (Background::Light, Token::ModeManual, [0x5E, 0x7F, 0x12], 64),
        (Background::Light, Token::ModeAuto, [0x25, 0x63, 0xEB], 26),
        (
            Background::Light,
            Token::ModeBypass,
            [0xD9, 0x2D, 0x20],
            160,
        ),
    ];
    for (mode, token, [red, green, blue], index) in table {
        let name = token.as_str();
        let at = |depth| Theme::new(mode, depth, DiffPalette::Standard).get(token);
        assert_eq!(
            at(Depth::TrueColor),
            Color::Rgb(red, green, blue),
            "{mode:?} {name}"
        );
        assert_eq!(at(Depth::Ansi256), Color::Indexed(index), "{mode:?} {name}");
        assert_eq!(at(Depth::None), Color::Reset, "{mode:?} {name}");
        assert_eq!(
            nearest_xterm_256([red, green, blue]),
            index,
            "{mode:?} {name}: the nearest 256-colour entry"
        );
        for diffs in [DiffPalette::Standard, DiffPalette::ColourBlindSafe] {
            assert_eq!(
                swatch(mode, diffs, token).rgb,
                [red, green, blue],
                "{mode:?} {name}"
            );
        }
    }
    let theme = Theme::default();
    let modes = [Token::ModeManual, Token::ModeAuto, Token::ModeBypass];
    for (at, token) in modes.iter().enumerate() {
        for other in &modes[at + 1..] {
            assert_ne!(theme.get(*token), theme.get(*other), "the modes differ");
        }
    }
}

/// The xterm 256-colour entry (cube or grey ramp) nearest `rgb`, by
/// squared distance; the lower index wins a tie.
fn nearest_xterm_256(rgb: [u8; 3]) -> u8 {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let cube = (0..216u16).map(|i| {
        let level = |n: u16| LEVELS[usize::from(n % 6)];
        (i + 16, [level(i / 36), level(i / 6), level(i)])
    });
    let grey = (0..24u16).map(|i| {
        let shade = u8::try_from(8 + 10 * i).unwrap();
        (i + 232, [shade, shade, shade])
    });
    let distance = |entry: [u8; 3]| -> u32 {
        entry
            .iter()
            .zip(rgb)
            .map(|(got, want)| u32::from(got.abs_diff(want)).pow(2))
            .sum()
    };
    let (index, _) = cube
        .chain(grey)
        .min_by_key(|(index, entry)| (distance(*entry), *index))
        .unwrap();
    u8::try_from(index).unwrap()
}

/// The chips' and tags' own colours (design spec §4, §9.1), from the `syn_*`
/// family: periwinkle for an `@path`, peach for an image chip, a soft teal for
/// a paste chip, at every depth,
/// nothing under `NO_COLOR`, and unlike one another, the accent and `err`,
/// so each kind of typed text reads as itself.
#[test]
fn each_chip_token_has_its_value_at_every_depth() {
    use ratatui::style::Color;
    let table = [
        (Background::Dark, Token::TagPath, [0x86, 0xAA, 0xF5], 111),
        (Background::Dark, Token::ChipImage, [0xF2, 0xC4, 0xA2], 223),
        (Background::Dark, Token::ChipPaste, [0x7F, 0xCF, 0xC8], 116),
        (Background::Light, Token::TagPath, [0x1E, 0x4E, 0xD0], 26),
        (Background::Light, Token::ChipImage, [0x7A, 0x35, 0x14], 94),
        (Background::Light, Token::ChipPaste, [0x14, 0x6E, 0x68], 23),
    ];
    for (mode, token, [red, green, blue], index) in table {
        let name = token.as_str();
        let at = |depth| Theme::new(mode, depth, DiffPalette::Standard).get(token);
        assert_eq!(
            at(Depth::TrueColor),
            Color::Rgb(red, green, blue),
            "{mode:?} {name}"
        );
        assert_eq!(at(Depth::Ansi256), Color::Indexed(index), "{mode:?} {name}");
        assert_eq!(at(Depth::None), Color::Reset, "{mode:?} {name}");
        assert_eq!(
            nearest_xterm_256([red, green, blue]),
            index,
            "{mode:?} {name}: the nearest 256-colour entry"
        );
    }
    for mode in [Background::Dark, Background::Light] {
        let theme = Theme::new(mode, Depth::TrueColor, DiffPalette::Standard);
        let kinds = [
            Token::TagPath,
            Token::ChipImage,
            Token::ChipPaste,
            Token::Accent,
            Token::Err,
        ];
        for (at, token) in kinds.iter().enumerate() {
            for other in &kinds[at + 1..] {
                assert_ne!(
                    theme.get(*token),
                    theme.get(*other),
                    "{mode:?}: the kinds differ"
                );
            }
        }
    }
}

/// The welcome neuron's axon fades from the accent into the background
/// (design spec §4): `axon_mid` is the accent mixed over `bg` at 70%,
/// `axon_far` at 45%, in dark and light, with the nearest 256-colour entry,
/// and nothing under `NO_COLOR`.
#[test]
fn the_axon_tokens_fade_the_accent_into_the_background() {
    use ratatui::style::Color;
    let mix = |accent: [u8; 3], bg: [u8; 3], percent: u32| -> [u8; 3] {
        let channel = |over: u8, under: u8| {
            u8::try_from(
                (u32::from(over) * percent + u32::from(under) * (100 - percent) + 50) / 100,
            )
            .unwrap()
        };
        [
            channel(accent[0], bg[0]),
            channel(accent[1], bg[1]),
            channel(accent[2], bg[2]),
        ]
    };
    let table = [
        (
            Background::Dark,
            Token::AxonMid,
            70,
            [0xB7, 0x53, 0x29],
            130,
        ),
        (Background::Dark, Token::AxonFar, 45, [0x7A, 0x3B, 0x21], 94),
        (
            Background::Light,
            Token::AxonMid,
            70,
            [0xCB, 0x75, 0x51],
            173,
        ),
        (
            Background::Light,
            Token::AxonFar,
            45,
            [0xDC, 0xA5, 0x8C],
            180,
        ),
    ];
    for (mode, token, percent, [red, green, blue], index) in table {
        let name = token.as_str();
        let rgb_of = |token| swatch(mode, DiffPalette::Standard, token).rgb;
        assert_eq!(
            mix(rgb_of(Token::Accent), rgb_of(Token::Bg), percent),
            [red, green, blue],
            "{mode:?} {name}: the accent over bg at {percent}%"
        );
        let at = |depth| Theme::new(mode, depth, DiffPalette::Standard).get(token);
        assert_eq!(
            at(Depth::TrueColor),
            Color::Rgb(red, green, blue),
            "{mode:?} {name}"
        );
        assert_eq!(at(Depth::Ansi256), Color::Indexed(index), "{mode:?} {name}");
        assert_eq!(at(Depth::None), Color::Reset, "{mode:?} {name}");
        assert_eq!(
            nearest_xterm_256([red, green, blue]),
            index,
            "{mode:?} {name}: the nearest 256-colour entry"
        );
        for diffs in [DiffPalette::Standard, DiffPalette::ColourBlindSafe] {
            assert_eq!(
                swatch(mode, diffs, token).rgb,
                [red, green, blue],
                "{mode:?} {name}"
            );
        }
    }
    for mode in [Background::Dark, Background::Light] {
        for depth in [Depth::TrueColor, Depth::Ansi256] {
            let theme = Theme::new(mode, depth, DiffPalette::Standard);
            let fade = [Token::Accent, Token::AxonMid, Token::AxonFar];
            for (at, token) in fade.iter().enumerate() {
                for other in &fade[at + 1..] {
                    assert_ne!(
                        theme.get(*token),
                        theme.get(*other),
                        "{mode:?} {depth:?}: they differ"
                    );
                }
            }
        }
    }
}
