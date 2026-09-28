use std::path::{Path, PathBuf};

use agent::config::DiffPalette;
use ratatui::style::Color;

use super::palette::{swatch, Swatch};
use super::{theme, with_theme, Depth, Mode, Theme, Token};

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// A token's entry in `tokens.json`: `{ "rgb": "#RRGGBB", "ansi256": n | null }`.
fn swatch_from_json(entry: &serde_json::Value, name: &str) -> Swatch {
    let hex = entry["rgb"]
        .as_str()
        .and_then(|rgb| rgb.strip_prefix('#'))
        .unwrap_or_else(|| panic!("{name}: no rgb"));
    let byte = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).unwrap();
    let ansi256 = match &entry["ansi256"] {
        serde_json::Value::Null => None,
        index => Some(u8::try_from(index.as_u64().unwrap()).unwrap()),
    };
    Swatch {
        rgb: [byte(0), byte(2), byte(4)],
        ansi256,
    }
}

fn token_named(name: &str) -> Token {
    Token::ALL
        .into_iter()
        .find(|token| token.as_str() == name)
        .unwrap_or_else(|| panic!("tokens.json has `{name}`, the theme has no such token"))
}

/// The module's values are exactly the design file's. This test goes with
/// `design/tui/` when the redesign is finished (roadmap PR 17).
#[test]
fn every_token_matches_the_design_file() {
    let path = repository().join("design/tui/tokens.json");
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    for (key, mode) in [("dark", Mode::Dark), ("light", Mode::Light)] {
        let set = json[key].as_object().unwrap();
        assert_eq!(set.len(), Token::ALL.len(), "{key}: token count");
        for (name, entry) in set {
            let token = token_named(name);
            assert_eq!(
                swatch(mode, DiffPalette::Standard, token),
                swatch_from_json(entry, name),
                "{key}.{name}"
            );
        }
        let safe = json["colour_blind_safe"][key].as_object().unwrap();
        for token in Token::ALL {
            let expected = safe.get(token.as_str()).map_or_else(
                || swatch(mode, DiffPalette::Standard, token),
                |entry| swatch_from_json(entry, token.as_str()),
            );
            assert_eq!(
                swatch(mode, DiffPalette::ColourBlindSafe, token),
                expected,
                "colour_blind_safe.{key}.{}",
                token.as_str()
            );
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

#[test]
fn the_ramp_blends_in_24_bit_and_steps_otherwise() {
    let dark = Theme::default();
    assert_eq!(dark.ramp(Token::Text, Token::Accent, 0.0), dark.text);
    assert_eq!(dark.ramp(Token::Text, Token::Accent, 1.0), dark.accent);
    assert_eq!(dark.ramp(Token::Text, Token::Accent, 7.0), dark.accent);
    // Halfway from #E8E6E1 to #FF7033.
    assert_eq!(
        dark.ramp(Token::Text, Token::Accent, 0.5),
        Color::Rgb(0xF4, 0xAB, 0x8A)
    );
    let indexed = Theme::new(Mode::Dark, Depth::Ansi256, DiffPalette::Standard);
    assert_eq!(
        indexed.ramp(Token::Text, Token::Accent, 0.1),
        indexed.accent
    );
    let none = Theme::new(Mode::Dark, Depth::None, DiffPalette::Standard);
    assert_eq!(none.ramp(Token::Text, Token::Accent, 0.1), Color::Reset);
}
