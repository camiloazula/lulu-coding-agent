//! A look as one line: copy and import, the line's form, the size, bad lines, fonts.

use serde_json::{json, Value};

use super::*;
use crate::theme::{AppearanceLook, Font, Hex, Refusal, TextSize};

fn installed(name: &str) -> bool {
    name == "Avenir Next"
}

/// `look` copied and imported again.
fn round(look: &AppearanceLook) -> (AppearanceLook, Option<String>) {
    AppearanceLook::from_share(&look.share(), &AppearanceLook::default(), installed)
        .expect("the line imports")
}

fn adjusted(preset: ThemePreset) -> AppearanceLook {
    let hex = |text: &str| Hex::read(text).expect("a colour");
    AppearanceLook::of(preset)
        .with_font(Font::Family("Avenir Next".into()))
        .with_accent(true, Some(hex("#3d59a1")))
        .with_background(true, Some(hex("#0b0c10")))
        .expect("dark enough")
        .with_foreground(false, Some(hex("#220011")))
}

/// A good line's JSON, which a test breaks one part of.
fn good() -> Value {
    serde_json::from_str(&AppearanceLook::of(ThemePreset::TokyoNight).share()[PREFIX.len()..])
        .expect("JSON")
}

fn line(json: &Value) -> String {
    format!("{PREFIX}{json}")
}

#[test]
fn a_theme_survives_copy_and_import() {
    let mut looks = vec![
        AppearanceLook::default(),
        AppearanceLook::default().with_font(Font::System),
    ];
    looks.extend(ThemePreset::ALL.map(AppearanceLook::of));
    looks.extend(ThemePreset::ALL.map(adjusted));
    for look in looks {
        assert_eq!(round(&look), (look.clone(), None), "{}", look.share());
    }
}

/// The line is the one the design writes: six colours as chosen, the
/// font only when it is not Inter, in this order.
#[test]
fn the_line_is_the_one_the_design_writes() {
    let look = AppearanceLook::of(ThemePreset::TokyoNight)
        .with_font(Font::System)
        .with_accent(true, Hex::read("#3d59a1").ok());
    assert_eq!(
        look.share(),
        "lulu-theme-v1:{\"preset\":\"tokyo-night\",\"font\":\"system\",\
         \"dark\":{\"accent\":\"#3d59a1\",\"background\":\"#1a1b26\",\"foreground\":\"#c0caf5\"},\
         \"light\":{\"accent\":\"#2959aa\",\"background\":\"#e6e7ed\",\"foreground\":\"#343b58\"}}"
    );
    assert!(!AppearanceLook::default().share().contains("font"));
    assert!(AppearanceLook::default().share().len() < MAX_BYTES / 4);
}

/// The text size is the window's, not the theme's: a line never carries
/// it, and an import leaves the size in force as it is.
#[test]
fn a_line_never_carries_the_size_and_an_import_keeps_the_one_in_force() {
    let large = TextSize::new(17).expect("in range");
    for look in [AppearanceLook::default(), adjusted(ThemePreset::Flexoki)] {
        let share = look.clone().with_size(large).share();
        assert_eq!(share, look.share(), "the size is not in the line");
        assert!(!share.contains("size"), "{share}");
    }
    let share = adjusted(ThemePreset::Flexoki).share();
    let current = AppearanceLook::default().with_size(large);
    let (look, missing) = AppearanceLook::from_share(&share, &current, installed).expect("imports");
    assert_eq!((look.size(), missing), (large, None), "the size stays");
    assert_eq!(look.preset(), ThemePreset::Flexoki, "the colours are taken");
    // An import over a default size leaves it default.
    let (look, _) =
        AppearanceLook::from_share(&share, &AppearanceLook::default(), installed).expect("imports");
    assert_eq!(look.size(), TextSize::DEFAULT);
}

#[test]
fn whitespace_round_a_line_is_fine() {
    let share = adjusted(ThemePreset::Flexoki).share();
    for padded in [format!("  {share}\n"), format!("\n\t{share}  \r\n")] {
        assert_eq!(
            AppearanceLook::from_share(&padded, &AppearanceLook::default(), installed)
                .map(|(look, _)| look),
            Ok(adjusted(ThemePreset::Flexoki))
        );
    }
}

/// A line is taken whole or not at all: each of `cases` is refused as it
/// says, and changes nothing.
fn refused(cases: Vec<(&str, String, Refusal)>) {
    for (what, text, refusal) in cases {
        assert_eq!(
            AppearanceLook::from_share(&text, &AppearanceLook::default(), installed),
            Err(refusal),
            "{what}"
        );
    }
}

/// A good line with one part of its JSON changed by `edit`.
fn broken(edit: &dyn Fn(&mut Value)) -> String {
    let mut json = good();
    edit(&mut json);
    line(&json)
}

#[test]
fn a_line_without_its_prefix_or_version_changes_nothing() {
    refused(vec![
        ("empty", String::new(), Refusal::NotATheme),
        ("blank", " \n ".into(), Refusal::NotATheme),
        ("no prefix", good().to_string(), Refusal::NotATheme),
        (
            "a prefix and no version",
            "lulu-theme-v:{}".into(),
            Refusal::NotATheme,
        ),
        (
            "version zero",
            format!("lulu-theme-v0:{}", good()),
            Refusal::NotATheme,
        ),
        (
            "not a number",
            format!("lulu-theme-vx:{}", good()),
            Refusal::NotATheme,
        ),
        ("no colon", "lulu-theme-v1".into(), Refusal::NotATheme),
        (
            "newer",
            format!("lulu-theme-v2:{}", good()),
            Refusal::NewerTheme(2),
        ),
        (
            "much newer",
            format!("lulu-theme-v17:{}", good()),
            Refusal::NewerTheme(17),
        ),
        (
            "a plus sign",
            format!("lulu-theme-v+1:{}", good()),
            Refusal::NotATheme,
        ),
        (
            "a leading zero",
            format!("lulu-theme-v01:{}", good()),
            Refusal::NotATheme,
        ),
        (
            "a leading zero on a later version",
            format!("lulu-theme-v02:{}", good()),
            Refusal::NotATheme,
        ),
        (
            "a version too long for a number",
            format!("lulu-theme-v99999999999:{}", good()),
            Refusal::NewerTheme(u32::MAX),
        ),
    ]);
}

#[test]
fn a_line_that_is_not_the_json_of_a_theme_changes_nothing() {
    refused(vec![
        (
            "not JSON",
            format!("{PREFIX}preset=lulu"),
            Refusal::NotATheme,
        ),
        (
            "truncated",
            {
                let full = line(&good());
                full[..full.len() - 3].to_string()
            },
            Refusal::NotATheme,
        ),
        ("a string", format!("{PREFIX}\"x\""), Refusal::NotATheme),
        (
            "a key at the top",
            broken(&|j| j["extra"] = json!(1)),
            Refusal::NotATheme,
        ),
        (
            "a key in dark",
            broken(&|j| j["dark"]["extra"] = json!("#000000")),
            Refusal::NotATheme,
        ),
        (
            "a key in light",
            broken(&|j| j["light"]["glint"] = json!("#000000")),
            Refusal::NotATheme,
        ),
        (
            "an unknown preset",
            broken(&|j| j["preset"] = json!("gruvbox")),
            Refusal::NotATheme,
        ),
        (
            "no preset",
            broken(&|j| {
                j.as_object_mut().unwrap().remove("preset");
            }),
            Refusal::NotATheme,
        ),
        (
            "no light",
            broken(&|j| {
                j.as_object_mut().unwrap().remove("light");
            }),
            Refusal::NotATheme,
        ),
        (
            "no accent",
            broken(&|j| {
                j["dark"].as_object_mut().unwrap().remove("accent");
            }),
            Refusal::NotATheme,
        ),
        (
            "a colour that is a number",
            broken(&|j| j["dark"]["accent"] = json!(255)),
            Refusal::NotATheme,
        ),
    ]);
}

#[test]
fn a_colour_that_is_not_six_hex_digits_changes_nothing() {
    let colour = |text: &str| Refusal::NotAColour(text.to_string());
    refused(vec![
        (
            "five digits",
            broken(&|j| j["dark"]["accent"] = json!("#12345")),
            colour("#12345"),
        ),
        (
            "not hex",
            broken(&|j| j["light"]["foreground"] = json!("#gggggg")),
            colour("#gggggg"),
        ),
        (
            "a name",
            broken(&|j| j["dark"]["background"] = json!("red")),
            colour("red"),
        ),
        (
            "eight digits",
            broken(&|j| j["dark"]["accent"] = json!("#12345678")),
            colour("#12345678"),
        ),
        (
            "no hash",
            broken(&|j| j["dark"]["accent"] = json!("3d59a1")),
            colour("3d59a1"),
        ),
    ]);
}

#[test]
fn a_background_its_mode_refuses_changes_nothing() {
    refused(vec![
        (
            "a background too light for dark",
            broken(&|j| j["dark"]["background"] = json!("#ffffff")),
            Refusal::Background { dark: true },
        ),
        (
            "a background too dark for light",
            broken(&|j| j["light"]["background"] = json!("#1a1b26")),
            Refusal::Background { dark: false },
        ),
        (
            "a mid-toned background",
            broken(&|j| j["dark"]["background"] = json!("#777777")),
            Refusal::Background { dark: true },
        ),
    ]);
}

#[test]
fn a_line_too_long_changes_nothing() {
    refused(vec![(
        "too long",
        format!("{PREFIX}{}", " ".repeat(MAX_BYTES) + "{}"),
        Refusal::TooLong,
    )]);
    // 2,049 bytes of otherwise good line, and exactly 2,048 of it.
    let full = line(&good());
    let pad = |to: usize| {
        format!(
            "{}{}",
            &full[..full.len() - 1],
            " ".repeat(to - full.len()) + "}"
        )
    };
    assert_eq!(pad(MAX_BYTES).len(), MAX_BYTES);
    assert!(
        AppearanceLook::from_share(&pad(MAX_BYTES), &AppearanceLook::default(), installed).is_ok()
    );
    assert_eq!(
        AppearanceLook::from_share(&pad(MAX_BYTES + 1), &AppearanceLook::default(), installed),
        Err(Refusal::TooLong)
    );
}

/// A font that is not installed does not cost the colours: the font in use
/// stays and the line says which was named.
#[test]
fn a_font_that_is_not_installed_keeps_the_colours() {
    let share = adjusted(ThemePreset::Catppuccin)
        .with_font(Font::Family("Comic Sans".into()))
        .share();
    let current = AppearanceLook::default().with_font(Font::Family("Avenir Next".into()));
    let (look, missing) = AppearanceLook::from_share(&share, &current, installed).expect("imports");
    assert_eq!(missing.as_deref(), Some("Comic Sans"));
    assert_eq!(look.font(), current.font(), "the font in use stays");
    assert_eq!(
        look,
        adjusted(ThemePreset::Catppuccin),
        "the colours are taken"
    );
    // A line with no font is Inter, whatever was in use.
    let share = AppearanceLook::of(ThemePreset::Flexoki).share();
    let (look, missing) = AppearanceLook::from_share(&share, &current, installed).expect("imports");
    assert_eq!((look.font(), missing), (&Font::Inter, None));
    // Naming Inter or the system's is never missing.
    for (name, font) in [("Inter", Font::Inter), ("system", Font::System)] {
        let mut json = good();
        json["font"] = json!(name);
        let (look, missing) =
            AppearanceLook::from_share(&line(&json), &current, |_| false).expect("imports");
        assert_eq!((look.font(), missing), (&font, None), "{name}");
    }
}

/// A colour equal to the preset's is not held, so a copy of an untouched
/// look imports as untouched.
#[test]
fn an_untouched_preset_imports_untouched() {
    for preset in ThemePreset::ALL {
        let (look, _) = round(&AppearanceLook::of(preset));
        assert!(!look.is_adjusted(), "{preset:?}");
        assert_eq!(look.settings(), AppearanceLook::of(preset).settings());
    }
}
