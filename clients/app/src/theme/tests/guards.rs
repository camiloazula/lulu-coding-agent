//! The guards: no module but the theme makes a colour, names one or sets type by value.

use super::*;

/// Each way a module could make a colour of its own, or reach one that
/// is not a token: a gpui or gpui-component constructor, a named colour,
/// a struct literal or path, a derivation of another colour, a hex code
/// with or without its `#`, gpui-component's named palette, and the
/// library theme itself (`cx.theme()`, whose palette holds colours
/// `theme_config` never sets). Views take every colour from [`tokens`].
fn makes_a_colour(code: &str) -> bool {
    const WAYS: [&str; 30] = [
        "rgb(",
        "rgba(",
        "hsla(",
        "hsl(",
        "Hsla {",
        "Rgba {",
        "Hsla::",
        "Rgba::",
        "black()",
        "white()",
        "red()",
        "green()",
        "blue()",
        "yellow()",
        "transparent_black()",
        "transparent_white()",
        "opacity(",
        ".lighten(",
        ".darken(",
        ".mix(",
        ".invert()",
        "Colorize",
        "parse_hex(",
        "Hex::new(",
        "Hex::of_rgb(",
        "ColorName",
        ".theme()",
        "ActiveTheme",
        "linear_gradient(",
        "linear_color_stop(",
    ];
    // A way that starts a name matches only where a name starts:
    // `anchored()` does not hold `red()`.
    let named = |way: &str| {
        code.match_indices(way).any(|(at, _)| {
            !way.starts_with(|ch: char| ch.is_ascii_alphabetic())
                || !code[..at].ends_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '_')
        })
    };
    if WAYS.iter().any(|way| named(way)) {
        return true;
    }
    // `"#1c1d20"`, `"#fff"`: a hex colour in a string.
    code.match_indices("\"#").any(|(at, _)| {
        let digits: String = code[at + 2..]
            .chars()
            .take_while(char::is_ascii_hexdigit)
            .collect();
        [3, 4, 6, 8].contains(&digits.len()) && code[at + 2 + digits.len()..].starts_with('"')
    })
}

#[test]
fn the_colour_scan_sees_each_way_to_make_one() {
    for planted in [
        "div().bg(rgb(0x161719))",
        "let c = rgba(0xffffff14);",
        "gpui_kit::hsla(0., 0., 1., 1.)",
        "let c = hsl(24., 100., 60.);",
        "Hsla { h: 0., s: 0., l: 1., a: 1. }",
        "Hsla::transparent_black()",
        "gpui_kit::white()",
        "t.accent.opacity(0.5)",
        "t.accent.lighten(0.1)",
        "t.bg.mix(t.text, 0.5)",
        "use gpui_kit::component::Colorize as _;",
        "Hsla::parse_hex(\"ff7033\")",
        "Hex::new(0xff0000).colour()",
        "Hex::of_rgb(1., 0., 0.)",
        "ColorName::Orange.scale(500)",
        "cx.theme().red",
        "use gpui_kit::component::ActiveTheme as _;",
        "\"#ff7033\"",
        "div().bg(linear_gradient(90., t.accent, t.surface))",
        "let stop = linear_color_stop(t.accent, 0.);",
    ] {
        assert!(makes_a_colour(planted), "{planted}");
    }
    for fine in [
        "div().bg(t.surface)",
        "tokens(cx).err",
        "Hex::read(text)",
        "Hex::of(t.accent)",
        "\"#1\" is a turn",
        "\"#heading\"",
        "let colour = if near_full { t.warn } else { t.accent };",
        "deferred(anchored().child(layer))",
    ] {
        assert!(!makes_a_colour(fine), "{fine}");
    }
}

/// Whether `path` is the theme module: `src/theme.rs` and what sits in
/// `src/theme/`, the one place a colour is made and a face is named.
fn is_the_theme_module(src: &Path, path: &Path) -> bool {
    path == src.join("theme.rs") || path.starts_with(src.join("theme"))
}

/// The lines of `source`, a file at `path` under `src`, that `flagged`
/// objects to; none for the theme module or a test file.
fn offenders_in(src: &Path, path: &Path, source: &str, flagged: fn(&str) -> bool) -> Vec<String> {
    if is_the_theme_module(src, path) || is_test_file(path.strip_prefix(src).unwrap()) {
        return Vec::new();
    }
    production_lines(source)
        .into_iter()
        .filter(|(_, code)| flagged(code))
        .map(|(line, code)| format!("{}:{line}: {}", path.display(), code.trim()))
        .collect()
}

/// Each way a module could set its type by value instead of by slot: a
/// size or a line in pixels, a face by name, a weight by name.
fn sets_type_by_value(code: &str) -> bool {
    const WAYS: [&str; 4] = ["text_size(", "line_height(", "font_family(", "FontWeight::"];
    WAYS.iter().any(|way| code.contains(way))
}

/// `app.md` §4: type is a slot, and nothing outside this module writes a
/// size, a line, a face or a weight.
#[test]
fn no_other_module_sets_type_by_value() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    let mut offenders = Vec::new();
    for path in &files {
        let source = std::fs::read_to_string(path).unwrap();
        offenders.extend(offenders_in(&src, path, &source, sets_type_by_value));
    }
    assert!(
        offenders.is_empty(),
        "type is set by value outside the theme module; use a slot (`Type`) instead:\n{}",
        offenders.join("\n")
    );
}

/// `app.md` §4: every colour is a token, and nothing outside the theme
/// module names one.
#[test]
fn no_other_module_names_a_colour() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    assert!(files.len() > 5, "{files:?}");
    let mut offenders = Vec::new();
    for path in &files {
        let source = std::fs::read_to_string(path).unwrap();
        offenders.extend(offenders_in(&src, path, &source, makes_a_colour));
    }
    assert!(
        offenders.is_empty(),
        "a colour is named outside the theme module; add a token there instead:\n{}",
        offenders.join("\n")
    );
}

/// The guards leave `src/theme.rs`, `src/theme/` and test files alone
/// and still catch the same line anywhere else, a view included.
#[test]
fn the_guards_exempt_the_theme_folder_and_test_files_only() {
    let src = Path::new("/app/src");
    let colour = "let c = rgb(0x161719);\nlet d = \"#ff7033\";\nlet e = Hex::parse_hex(\"x\");\n";
    let face = "let t = div().font_family(\"Inter\");\n";
    for (path, flagged_colours, flagged_faces) in [
        ("/app/src/theme.rs", 0, 0),
        ("/app/src/theme/presets.rs", 0, 0),
        ("/app/src/theme/deep/er.rs", 0, 0),
        ("/app/src/views/tests.rs", 0, 0),
        ("/app/src/views/shell/tests/row_keys.rs", 0, 0),
        ("/app/src/views/shell_tests/rows.rs", 0, 0),
        ("/app/src/views/settings/mod.rs", 3, 1),
        ("/app/src/views/theme.rs", 3, 1),
        ("/app/src/themes.rs", 3, 1),
        ("/app/src/theme_extra.rs", 3, 1),
    ] {
        let path = Path::new(path);
        assert_eq!(
            offenders_in(src, path, colour, makes_a_colour).len(),
            flagged_colours,
            "{}",
            path.display()
        );
        assert_eq!(
            offenders_in(src, path, face, sets_type_by_value).len(),
            flagged_faces,
            "{}",
            path.display()
        );
    }
}
