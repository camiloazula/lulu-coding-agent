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
