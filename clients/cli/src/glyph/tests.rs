use std::path::{Path, PathBuf};

use super::{Glyph, SPINNER};
use crate::theme::{theme, Token};

/// Each glyph, its symbol and its one meaning, as design spec §5 lists them.
#[test]
fn each_glyph_has_its_symbol_and_one_meaning() {
    use Token::{Accent, Err, Hint, ModeAuto, ModeBypass, ModeDefault, Muted, Ok, Warn};
    let table = [
        (Glyph::Prompt, "❯", "the input prompt", Accent),
        (Glyph::YourMessage, "▌", "your message", Accent),
        (Glyph::Reasoning, "◇", "the model's reasoning", Hint),
        (Glyph::Done, "✓", "a step done", Ok),
        (Glyph::Running, "⠋", "a step or turn running", Accent),
        (Glyph::Failed, "✗", "failed", Err),
        (
            Glyph::Halted,
            "⊘",
            "waiting on you, or stopped by you",
            Warn,
        ),
        (Glyph::Incomplete, "▲", "stopped before finishing", Warn),
        (Glyph::Retried, "↻", "a draft rejected and retried", Hint),
        (Glyph::Notice, "→", "a notice from Lulu", Muted),
        (Glyph::Focus, "›", "the focused row", Accent),
        (Glyph::Chosen, "●", "the chosen option", Accent),
        (Glyph::Unchosen, "○", "the other options", Hint),
        (Glyph::Folded, "▸", "folded", Hint),
        (Glyph::Unfolded, "▾", "unfolded", Hint),
        (Glyph::Output, "└", "a step's output", Hint),
        (Glyph::Queued, "↳", "a queued message", Hint),
        (Glyph::Meter, "▰", "a context meter cell", Accent),
        (
            Glyph::ModeDefault,
            "●",
            "permission mode default",
            ModeDefault,
        ),
        (Glyph::ModeAuto, "◆", "permission mode auto", ModeAuto),
        (Glyph::ModeBypass, "▲", "permission mode bypass", ModeBypass),
    ];
    assert_eq!(table.len(), Glyph::ALL.len(), "every glyph is pinned");
    for (glyph, symbol, meaning, token) in table {
        assert_eq!(glyph.as_str(), symbol, "{meaning}");
        assert_eq!(glyph.to_string(), symbol, "{meaning}");
        assert_eq!(glyph.marker(), format!("{symbol} "), "{meaning}");
        assert_eq!(glyph.token(), token, "{meaning}");
        let span = glyph.span();
        assert_eq!(span.content, glyph.marker(), "{meaning}");
        assert_eq!(span.style.fg, Some(theme().get(token)), "{meaning}");
        assert_eq!(
            unicode_width::UnicodeWidthStr::width(symbol),
            1,
            "{meaning}: one cell"
        );
    }
}

/// The symbols two variants may share (spec §5), each pair always drawn
/// beside words that tell it apart: the default mode's `●` is the chosen
/// mode, and `▲` asks for attention, whether a turn stopped before
/// finishing or the mode runs no checks. No other symbol is shared.
const SHARED: [(Glyph, Glyph); 2] = [
    (Glyph::Chosen, Glyph::ModeDefault),
    (Glyph::Incomplete, Glyph::ModeBypass),
];

/// One glyph, one meaning: no two meanings share a symbol, bar the
/// [`SHARED`] pairs, and no spinner frame doubles as anything else.
#[test]
fn no_two_meanings_share_a_symbol() {
    for (glyph, twin) in SHARED {
        assert_eq!(glyph.as_str(), twin.as_str(), "{glyph:?} and {twin:?}");
    }
    let mut symbols: Vec<&str> = Glyph::ALL
        .iter()
        .filter(|glyph| !SHARED.iter().any(|(_, twin)| twin == *glyph))
        .map(|glyph| glyph.as_str())
        .collect();
    symbols.extend(&SPINNER[1..]);
    let count = symbols.len();
    symbols.sort_unstable();
    symbols.dedup();
    assert_eq!(symbols.len(), count, "a symbol is used for two meanings");
}

#[test]
fn the_helpers_pick_the_glyph_for_the_state() {
    assert_eq!(Glyph::fold(false), Glyph::Folded);
    assert_eq!(Glyph::fold(true), Glyph::Unfolded);
    assert_eq!(Glyph::choice(true), Glyph::Chosen);
    assert_eq!(Glyph::choice(false), Glyph::Unchosen);
    assert_eq!(Glyph::spinner(0), Glyph::Running.as_str());
    assert_eq!(Glyph::spinner(1), "⠙");
    assert_eq!(Glyph::spinner(SPINNER.len() + 2), "⠹");
}

/// Each permission mode has its own glyph and token, and shows as the
/// glyph and its word, both in that token: in dark and light, and under
/// `NO_COLOR` the three glyphs still differ.
#[test]
fn each_mode_has_its_glyph_and_token() {
    use agent::config::DiffPalette;
    use capability_permission::Mode;

    use crate::theme::{with_theme, Depth, Mode as Background, Theme};
    let table = [
        (Mode::Default, Glyph::ModeDefault, "●", Token::ModeDefault),
        (Mode::Auto, Glyph::ModeAuto, "◆", Token::ModeAuto),
        (Mode::Bypass, Glyph::ModeBypass, "▲", Token::ModeBypass),
    ];
    for background in [Background::Dark, Background::Light] {
        for depth in [Depth::TrueColor, Depth::Ansi256, Depth::None] {
            let theme = Theme::new(background, depth, DiffPalette::Standard);
            with_theme(theme, || {
                for (mode, glyph, symbol, token) in table {
                    assert_eq!(Glyph::mode(mode), glyph);
                    assert_eq!(glyph.token(), token);
                    let [icon, word] = Glyph::mode_spans(mode);
                    assert_eq!(icon.content, symbol);
                    assert_eq!(word.content, format!(" {}", mode.as_str()));
                    for span in [icon, word] {
                        assert_eq!(span.style.fg, Some(theme.get(token)), "{mode:?}");
                    }
                }
            });
        }
    }
    let mut symbols: Vec<&str> = table.iter().map(|(_, glyph, ..)| glyph.as_str()).collect();
    symbols.sort_unstable();
    symbols.dedup();
    assert_eq!(symbols.len(), 3, "the shapes alone tell the modes apart");
}

/// The overloaded symbols the redesign retired (spec §5): never drawn again.
const RETIRED: [char; 7] = ['◉', '◐', '☑', '⎿', '┃', '⚠', '⌕'];

#[test]
fn no_retired_symbol_is_in_the_vocabulary() {
    for glyph in Glyph::ALL {
        assert!(
            !glyph.as_str().chars().any(|ch| RETIRED.contains(&ch)),
            "{glyph:?}"
        );
    }
}

pub(crate) fn source_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

pub(crate) fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

/// The production lines of a source file: comments are skipped, and the
/// file ends at its inline `#[cfg(test)] mod … {` block.
pub(crate) fn production_lines(source: &str) -> Vec<(usize, &str)> {
    let lines: Vec<&str> = source.lines().collect();
    let mut out = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        let next = lines.get(at + 1).map_or("", |next| next.trim());
        if trimmed == "#[cfg(test)]" && next.starts_with("mod ") && next.ends_with('{') {
            break;
        }
        if trimmed.starts_with("//") {
            continue;
        }
        let code = line.split(" // ").next().unwrap_or(line);
        out.push((at + 1, code));
    }
    out
}

/// A status glyph written as a literal: any vocabulary symbol, spinner frame
/// or retired symbol. `→` and `└` are also an arrow key's name and a table
/// corner, so for those only a string opening with the marker counts.
fn status_literal(code: &str) -> Option<String> {
    let dual = [Glyph::Notice, Glyph::Output];
    let mut symbols: Vec<char> = Glyph::ALL
        .iter()
        .filter(|glyph| !dual.contains(glyph))
        .flat_map(|glyph| glyph.as_str().chars())
        .collect();
    symbols.extend(SPINNER.iter().flat_map(|frame| frame.chars()));
    symbols.extend(RETIRED);
    if let Some(ch) = code.chars().find(|ch| symbols.contains(ch)) {
        return Some(ch.to_string());
    }
    dual.iter()
        .map(|glyph| format!("\"{}", glyph.marker()))
        .find(|marker| code.contains(marker.as_str()))
}

#[test]
fn no_status_glyph_is_written_outside_the_vocabulary() {
    let root = source_root();
    let exempt = |path: &Path| {
        path == root.join("glyph.rs")
            || path.starts_with(root.join("glyph"))
            // The screenshot rasteriser draws symbols from primitives, and
            // the screenshot module is test-only.
            || path.starts_with(root.join("tui/screenshots"))
            || path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name == "tests.rs" || name.ends_with("_tests.rs"))
    };
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    assert!(files.iter().any(|path| path.ends_with("turn/render.rs")));
    let offenders: Vec<String> = files
        .iter()
        .filter(|path| !exempt(path))
        .flat_map(|path| {
            let source = std::fs::read_to_string(path).unwrap();
            production_lines(&source)
                .into_iter()
                .filter_map(|(at, code)| {
                    status_literal(code)
                        .map(|glyph| format!("{}:{at}: {glyph} in {}", path.display(), code.trim()))
                })
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(
        offenders.is_empty(),
        "status glyphs come from the vocabulary (crate::glyph::Glyph):\n{}",
        offenders.join("\n")
    );
}

#[test]
fn the_scan_sees_a_literal_but_not_a_comment_or_a_test() {
    let source = "let a = \"✓ done\";\n// ✗ in a comment\nlet b = x; // ● trailing\nlet c = (\"→\", \"edit\");\nlet d = \"→ notice\";\n#[cfg(test)]\nmod tests {\nlet e = \"⚠\";\n}\n";
    let found: Vec<(usize, Option<String>)> = production_lines(source)
        .into_iter()
        .map(|(at, code)| (at, status_literal(code)))
        .collect();
    assert_eq!(
        found,
        [
            (1, Some("✓".to_string())),
            (3, None),
            (4, None),
            (5, Some("\"→ ".to_string())),
        ]
    );
}

/// `↳` is the vocabulary's (§5): written as a literal anywhere else, the
/// scan names it. Seven retired symbols, as §5 lists them.
#[test]
fn the_queued_glyph_is_a_status_literal_and_seven_symbols_are_retired() {
    assert_eq!(
        status_literal("let row = format!(\"↳ {text}\");").as_deref(),
        Some("↳")
    );
    assert_eq!(status_literal("let row = Glyph::Queued.span();"), None);
    assert_eq!(RETIRED.len(), 7);
    assert!(RETIRED.contains(&'⌕'));
}
