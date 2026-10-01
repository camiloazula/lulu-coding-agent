use std::path::{Path, PathBuf};

use agent::config::DiffPalette;

use super::palette::swatch;
use super::{theme, with_theme, Depth, Mode, Theme, Token};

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
        (Mode::Dark, [0xFF, 0x70, 0x33]),
        (Mode::Light, [0xB6, 0x3C, 0x0A]),
    ] {
        for diffs in [DiffPalette::Standard, DiffPalette::ColourBlindSafe] {
            assert_eq!(swatch(mode, diffs, Token::Accent).rgb, rgb, "{mode:?}");
        }
    }
}

/// Every `.rs` file under the workspace's source folders.
fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

#[test]
fn no_colour_is_constructed_outside_the_theme_module() {
    let root = repository();
    let cli = root.join("clients/cli/src");
    let allowed = |path: &Path| {
        path.starts_with(cli.join("theme")) || path == cli.join("tui/screenshots/raster.rs")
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
            source
                .lines()
                .enumerate()
                .filter(|(_, line)| {
                    line.contains("Color::Rgb(") || line.contains("Color::Indexed(")
                })
                .map(|(at, line)| format!("{}:{}: {}", path.display(), at + 1, line.trim()))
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
    let light = Theme::new(Mode::Light, Depth::TrueColor, DiffPalette::Standard);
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
        (Mode::Dark, Token::ModeDefault, [0xB5, 0xD4, 0x6A], 149),
        (Mode::Dark, Token::ModeAuto, [0x5B, 0x9C, 0xFF], 75),
        (Mode::Dark, Token::ModeBypass, [0xFF, 0x5C, 0x5C], 203),
        (Mode::Light, Token::ModeDefault, [0x5E, 0x7F, 0x12], 64),
        (Mode::Light, Token::ModeAuto, [0x25, 0x63, 0xEB], 26),
        (Mode::Light, Token::ModeBypass, [0xD9, 0x2D, 0x20], 160),
    ];
    for (mode, token, [r, g, b], index) in table {
        let name = token.as_str();
        let at = |depth| Theme::new(mode, depth, DiffPalette::Standard).get(token);
        assert_eq!(at(Depth::TrueColor), Color::Rgb(r, g, b), "{mode:?} {name}");
        assert_eq!(at(Depth::Ansi256), Color::Indexed(index), "{mode:?} {name}");
        assert_eq!(at(Depth::None), Color::Reset, "{mode:?} {name}");
        assert_eq!(
            nearest_xterm_256([r, g, b]),
            index,
            "{mode:?} {name}: the nearest 256-colour entry"
        );
        for diffs in [DiffPalette::Standard, DiffPalette::ColourBlindSafe] {
            assert_eq!(swatch(mode, diffs, token).rgb, [r, g, b], "{mode:?} {name}");
        }
    }
    let theme = Theme::default();
    let modes = [Token::ModeDefault, Token::ModeAuto, Token::ModeBypass];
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
        let v = u8::try_from(8 + 10 * i).unwrap();
        (i + 232, [v, v, v])
    });
    let distance = |entry: [u8; 3]| -> u32 {
        entry
            .iter()
            .zip(rgb)
            .map(|(a, b)| u32::from(a.abs_diff(b)).pow(2))
            .sum()
    };
    let (index, _) = cube
        .chain(grey)
        .min_by_key(|(index, entry)| (distance(*entry), *index))
        .unwrap();
    u8::try_from(index).unwrap()
}
