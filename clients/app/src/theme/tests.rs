//! The theme's tests: the tokens, each set's roles, the config, sizes and colours read.
#![expect(
    clippy::unreadable_literal,
    reason = "each colour reads as `app.md` §4 writes it, `#rrggbb`"
)]
use std::path::Path;

use agent::config::{AppearanceSettings, ColourSettings};

use super::chosen::{config_of, BUNDLED_FONTS, MONO_FONT, UI_FONT};
use super::library_theme::{hex, theme_config};
use super::*;
use crate::source_scan::{is_test_file, production_lines, rust_files};

mod guards;
mod sizes;

#[test]
fn the_tokens_are_the_spec_values() {
    let (dark, light) = (Tokens::dark(), Tokens::light());
    assert_eq!(hex(dark.bg), "#161719");
    assert_eq!(hex(dark.accent), "#ff7033", "Lulu orange");
    assert_eq!(hex(light.accent), "#b63c0a");
    assert_eq!(hex(dark.raised), "#ffffff14", "white 8%");
    assert_eq!(hex(light.raised), "#0000000f", "black 6%");
    assert_eq!(hex(dark.accent_soft), "#ff703329", "accent 16%");
    assert_eq!(hex(light.accent_soft), "#b63c0a1f", "accent 12%");
    assert_eq!(hex(dark.diff_add), "#8fc26b1f", "ok 12%");
    assert_eq!(hex(light.sign_remove), "#d92d2047", "err 28%");
    assert_eq!(hex(dark.ahead), "#a78bfa", "violet, ahead of the remote");
    assert_eq!(hex(light.ahead), "#7c3aed");
    assert_eq!(hex(light.surface), "#ffffff");
    assert_eq!(hex(dark.scrim), "#00000059", "black 35%");
    assert_eq!(hex(light.scrim), "#00000033", "black 20%");
}

/// The hue of a token in degrees.
fn hue(colour: Hsla) -> f32 {
    colour.h * 360.
}

/// Whether `degrees` lies in `from..to` (a band across 0° wraps).
fn within(degrees: f32, from: f32, to: f32) -> bool {
    if from <= to {
        (from..=to).contains(&degrees)
    } else {
        degrees >= from || degrees <= to
    }
}

/// Every preset in both modes: the token set it draws.
fn every_set() -> impl Iterator<Item = (ThemePreset, Tokens)> {
    ThemePreset::ALL.into_iter().flat_map(|preset| {
        [true, false]
            .into_iter()
            .map(move |dark| (preset, presets::tokens(preset, dark)))
    })
}

fn mode(tokens: &Tokens) -> &'static str {
    if tokens.dark {
        "dark"
    } else {
        "light"
    }
}

/// `app.md` §4: a role is one thing in every set. Each colour role keeps
/// its hue band (what it means: green is done, red failed, amber
/// attention, blue auto, violet ahead; the accent is orange in Lulu's own
/// and the preset's identity in the others), the text roles keep their
/// order of contrast with the ground, and the surfaces keep their order,
/// so an element painted by role reads the same in dark and light, under
/// any preset. The bands are as wide as the presets' own colours need and
/// never overlap where a meaning must stay apart (`ok` and `warn`).
#[test]
fn each_role_means_the_same_in_every_set() {
    for (role, from, to) in [
        (Role::Ok, 70., 120.),
        (Role::Warn, 30., 50.),
        (Role::Err, 340., 12.),
        (Role::Ahead, 245., 275.),
        (Role::ModeManual, 65., 120.),
        (Role::ModeAuto, 200., 230.),
        (Role::ModeBypass, 340., 12.),
        (Role::TagPath, 200., 235.),
        (Role::ChipImage, 15., 35.),
        (Role::ChipPaste, 165., 190.),
    ] {
        for (preset, tokens) in every_set() {
            let degrees = hue(tokens.of(role));
            assert!(
                within(degrees, from, to),
                "{role:?} is {degrees:.0}° in {preset:?} {}, not {from}..{to}",
                mode(&tokens)
            );
        }
    }
    // Lulu's own accent is orange; the other presets' is their identity.
    for dark in [true, false] {
        let tokens = presets::tokens(ThemePreset::Lulu, dark);
        let degrees = hue(tokens.accent);
        assert!(within(degrees, 10., 30.), "Lulu's accent is {degrees:.0}°");
    }
    for (preset, tokens) in every_set() {
        let name = format!("{preset:?} {}", mode(&tokens));
        let away = |role: Role| (tokens.of(role).l - tokens.bg.l).abs();
        assert!(
            away(Role::Text) > away(Role::Muted) && away(Role::Muted) > away(Role::Hint),
            "text, muted and hint fade towards the ground in {name}"
        );
        assert!(
            away(Role::Hint) > away(Role::Line),
            "a line is quieter than hint in {name}"
        );
        assert!(
            tokens.sunk.l < tokens.bg.l && tokens.bg.l < tokens.surface.l,
            "sunk, bg, surface rise in {name}"
        );
    }
}

/// The floors every preset's sets are held to (WCAG 2): text 7:1 on the
/// ground, muted 4.5:1 on the ground and on a card, the accent 4.5:1 on
/// both (so the window's colour on an accent button reads too, contrast
/// being symmetric) and each status colour 3:1 on both, the floor for a
/// graphic.
#[test]
fn every_set_reads() {
    use derive::contrast;
    for (preset, tokens) in every_set() {
        let name = format!("{preset:?} {}", mode(&tokens));
        assert!(
            contrast(tokens.text, tokens.bg) >= 7.0,
            "{name}: text on bg is {:.2}",
            contrast(tokens.text, tokens.bg)
        );
        for (role, floor) in [
            (Role::Muted, 4.5),
            (Role::Accent, 4.5),
            (Role::Ok, 3.0),
            (Role::Warn, 3.0),
            (Role::Err, 3.0),
            (Role::Ahead, 3.0),
            (Role::ModeManual, 3.0),
            (Role::ModeAuto, 3.0),
            (Role::ModeBypass, 3.0),
            (Role::TagPath, 3.0),
            (Role::ChipImage, 3.0),
            (Role::ChipPaste, 3.0),
        ] {
            for (ground, on) in [(tokens.bg, "bg"), (tokens.surface, "surface")] {
                let ratio = contrast(tokens.of(role), ground);
                assert!(
                    ratio >= floor,
                    "{name}: {role:?} on {on} is {ratio:.2}, under {floor}"
                );
            }
        }
    }
}

/// Lulu untouched is the look the app has always had: the default look
/// draws `Tokens::dark()` and `Tokens::light()`, whose values are the
/// spec's (`the_tokens_are_the_spec_values`), in Inter.
#[test]
fn lulu_untouched_is_todays_tokens() {
    let look = AppearanceLook::default();
    assert_eq!(look.preset(), ThemePreset::Lulu);
    assert_eq!(look.font(), &Font::Inter);
    assert_eq!(look.tokens(true), Tokens::dark());
    assert_eq!(look.tokens(false), Tokens::light());
    assert_eq!(AppearanceLook::of(ThemePreset::Lulu), look);
    assert_eq!(look.settings(), None, "the default look writes nothing");
}

/// A look with something adjusted in each mode and a font.
fn adjusted_look(preset: ThemePreset) -> AppearanceLook {
    let hex = |text: &str| Hex::read(text).expect("a colour");
    AppearanceLook::of(preset)
        .with_font(Font::Family("Avenir Next".into()))
        .with_accent(true, Some(hex("#3D59A1")))
        .with_background(true, Some(hex("#0b0c10")))
        .expect("dark enough")
        .with_foreground(true, Some(hex("#ffeedd")))
        .with_background(false, Some(hex("#ffffff")))
        .expect("light enough")
        .with_foreground(false, Some(hex("#220011")))
}

/// `app.appearance` is read into a look and written back from it, in each
/// preset, with colours, a font, or nothing; and what cannot be used is
/// dropped, one part at a time, and named.
#[test]
fn the_config_is_read_and_written() {
    let installed = |name: &str| name == "Avenir Next";
    let (default, said) = AppearanceLook::read(None, installed);
    assert_eq!((default, said), (AppearanceLook::default(), Vec::new()));
    for preset in ThemePreset::ALL {
        for look in [
            AppearanceLook::of(preset),
            AppearanceLook::of(preset).with_font(Font::System),
            adjusted_look(preset),
        ] {
            let written = look.settings();
            assert_eq!(written.is_none(), look == AppearanceLook::default());
            let (read, said) = AppearanceLook::read(written.as_ref(), installed);
            assert_eq!(read, look, "{preset:?}");
            assert!(said.is_empty(), "{preset:?}: {said:?}");
        }
    }
    let written = adjusted_look(ThemePreset::Lulu)
        .settings()
        .expect("written");
    assert_eq!(written.preset, None, "Lulu is the unset preset");
    assert_eq!(written.font.as_deref(), Some("Avenir Next"));
    assert_eq!(written.dark.accent.as_deref(), Some("#3d59a1"), "as typed");
    assert_eq!(written.light.accent, None, "an unset colour writes nothing");

    // Each bad part is dropped on its own; its neighbours stay.
    let settings = AppearanceSettings {
        preset: Some(ThemePreset::Lulu),
        font: Some("Comic Sans".to_string()),
        font_size: None,
        dark: ColourSettings {
            accent: Some("blue".to_string()),
            background: Some("#0b0c10".to_string()),
            foreground: Some("#12345".to_string()),
        },
        light: ColourSettings {
            accent: Some("#2563eb".to_string()),
            background: Some("#777777".to_string()),
            foreground: Some("#220011".to_string()),
        },
    };
    let (look, said) = AppearanceLook::read(Some(&settings), installed);
    assert_eq!(look.font(), &Font::Inter, "the font is dropped");
    assert_eq!(look.adjustment(true).accent, None);
    assert_eq!(look.adjustment(true).foreground, None);
    assert_eq!(look.adjustment(true).background, Hex::read("#0b0c10").ok());
    assert_eq!(look.adjustment(false).background, None, "mid-toned");
    assert_eq!(look.adjustment(false).foreground, Hex::read("#220011").ok());
    assert_eq!(
        look.adjustment(false).accent,
        Hex::read("#2563eb").ok(),
        "Lulu's light blue is its own, not the preset's accent"
    );
    assert_eq!(said.len(), 4, "{said:?}");
    for (at, expected) in [
        "app.appearance.font: `Comic Sans`",
        "app.appearance.dark.accent: `blue` is not a colour",
        "app.appearance.dark.foreground: `#12345` is not a colour",
        "app.appearance.light.background: That background is too dark for light mode",
    ]
    .into_iter()
    .enumerate()
    {
        assert!(said[at].starts_with(expected), "{at}: {said:?}");
    }
    // A value equal to the preset's own is not held.
    let own = AppearanceSettings {
        dark: ColourSettings {
            accent: Some("#FF7033".to_string()),
            ..ColourSettings::default()
        },
        ..AppearanceSettings::default()
    };
    assert_eq!(
        AppearanceLook::read(Some(&own), installed).0,
        AppearanceLook::default()
    );
}

/// A family the config names that is not installed at start is drawn as
/// Inter, and the name stays in what the next change writes, whatever the
/// change is, until another font is chosen: a font missing for a launch
/// (a drive not mounted) is not erased by an unrelated change.
#[test]
fn a_font_missing_at_launch_is_kept_in_the_config_until_another_is_chosen() {
    let settings = AppearanceSettings {
        font: Some("Avenir Next".to_string()),
        ..AppearanceSettings::default()
    };
    let (look, said) = AppearanceLook::read(Some(&settings), |_| false);
    assert_eq!(look.font(), &Font::Inter, "drawn as Inter");
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(look.settings(), Some(settings.clone()), "and still written");

    let hex = Hex::read("#3d59a1").expect("a colour");
    let changed = look.clone().with_accent(true, Some(hex));
    assert_eq!(
        changed.settings().expect("written").font.as_deref(),
        Some("Avenir Next"),
        "a colour changes, the font stays"
    );
    let other = look.clone().with_preset(ThemePreset::Flexoki);
    assert_eq!(
        other.settings().expect("written").font.as_deref(),
        Some("Avenir Next"),
        "a preset starts over and keeps the font"
    );
    assert_eq!(
        look.clone().cleared().settings(),
        Some(settings),
        "so does Reset"
    );
    // Another font, Inter included, is a choice and ends it.
    assert_eq!(look.clone().with_font(Font::Inter).settings(), None);
    assert_eq!(
        look.with_font(Font::System)
            .settings()
            .expect("written")
            .font
            .as_deref(),
        Some("system")
    );
    // A font that is installed is the font, and nothing is left over.
    let (found, said) = AppearanceLook::read(
        Some(&AppearanceSettings {
            font: Some("Avenir Next".to_string()),
            ..AppearanceSettings::default()
        }),
        |name| name == "Avenir Next",
    );
    assert!(said.is_empty());
    assert_eq!(found.font(), &Font::Family("Avenir Next".into()));
}

fn size_of(px: u32) -> TextSize {
    TextSize::new(px).expect("in range")
}

fn size_setting(px: u32) -> AppearanceSettings {
    AppearanceSettings {
        font_size: Some(px),
        ..AppearanceSettings::default()
    }
}

fn every_size() -> impl Iterator<Item = TextSize> {
    TextSize::RANGE.map(|px| TextSize::new(px).expect("in range"))
}

/// Unset is the default size and writes nothing; a size in range is used
/// and written back; the default in the file is held as the default and
/// left out of the next write.
#[test]
fn the_size_is_read_and_written() {
    let (look, said) = AppearanceLook::read(None, |_| false);
    assert_eq!((look.size(), said.len()), (TextSize::DEFAULT, 0));
    assert_eq!(look.settings(), None, "the default size writes nothing");
    for px in TextSize::RANGE {
        let (look, said) = AppearanceLook::read(Some(&size_setting(px)), |_| false);
        assert_eq!(look.size(), size_of(px), "{px}");
        assert!(said.is_empty(), "{px}: {said:?}");
        let written = look.settings();
        if px == TextSize::DEFAULT.px() {
            assert_eq!(written, None, "14 is omitted on the next save");
        } else {
            assert_eq!(written, Some(size_setting(px)), "{px}");
        }
    }
    // The size is written beside whatever else is held.
    let look = AppearanceLook::of(ThemePreset::Flexoki).with_size(size_of(16));
    let written = look.settings().expect("written");
    assert_eq!(written.font_size, Some(16));
    assert_eq!(written.preset, Some(ThemePreset::Flexoki));
    assert_eq!(AppearanceLook::read(Some(&written), |_| false).0, look);
}

/// A size outside the scale is taken as the nearest bound and named in the
/// log; the next save writes the bound.
#[test]
fn a_size_out_of_range_is_the_nearest_bound_and_named() {
    for (px, bound) in [(0, 13), (12, 13), (18, 17), (40, 17), (u32::MAX, 17)] {
        let (look, said) = AppearanceLook::read(Some(&size_setting(px)), |_| false);
        assert_eq!(look.size(), size_of(bound), "{px}");
        assert_eq!(said.len(), 1, "{px}: {said:?}");
        assert_eq!(
            said[0],
            format!("app.appearance.font_size: {px} is outside 13 to 17, so {bound} is used")
        );
        assert_eq!(look.settings(), Some(size_setting(bound)), "{px}");
    }
    // Its neighbours stay: the size is one part among the others.
    let settings = AppearanceSettings {
        font: Some("Comic Sans".to_string()),
        font_size: Some(99),
        ..AppearanceSettings::default()
    };
    let (look, said) = AppearanceLook::read(Some(&settings), |_| false);
    assert_eq!(look.size(), TextSize::MAX);
    assert_eq!(said.len(), 2, "{said:?}");
}

/// The text size is not a colour: a preset, Reset, a font and an accent
/// each keep it, and the look hands it to its token sets.
#[test]
fn the_size_survives_every_change_but_its_own() {
    let large = size_of(17);
    let look = AppearanceLook::default().with_size(large);
    let hex = Hex::read("#3d59a1").expect("a colour");
    for changed in [
        look.clone().with_preset(ThemePreset::Flexoki),
        look.clone().with_preset(ThemePreset::Flexoki).cleared(),
        look.clone().cleared(),
        look.clone().with_font(Font::System),
        look.clone().with_accent(true, Some(hex)),
        look.clone()
            .with_named_accent(&presets::accents(ThemePreset::Lulu)[1]),
    ] {
        assert_eq!(changed.size(), large);
    }
    assert_eq!(look.clone().with_size(size_of(13)).size().px(), 13);
    assert_eq!(
        AppearanceLook::of(ThemePreset::Flexoki).size(),
        TextSize::DEFAULT
    );
    for dark in [true, false] {
        assert_eq!(look.tokens(dark).size, large, "dark {dark}");
        assert_eq!(
            AppearanceLook::default().tokens(dark).size,
            TextSize::DEFAULT
        );
    }
    assert_eq!(
        Tokens {
            size: TextSize::DEFAULT,
            ..look.tokens(true)
        },
        AppearanceLook::default().tokens(true),
        "only the size differs from the default look's tokens"
    );
}

/// gpui-component's rem is the size's `Ui` text, so its inputs and
/// selects follow, and its code is `Ui`'s code size.
#[test]
fn the_library_theme_follows_the_size() {
    for size in every_size() {
        let look = AppearanceLook::default().with_size(size);
        let json = theme_config("t", &look.tokens(true), UI_FONT, MONO_FONT);
        assert_eq!(json["font.size"], serde_json::json!(size.rem()), "{size:?}");
        assert_eq!(
            json["mono_font.size"],
            serde_json::json!(TextRole::Ui.code_size_at(size)),
            "{size:?}"
        );
    }
}

#[test]
fn a_colour_is_read_as_rrggbb() {
    for (text, expected) in [
        ("#7aa2f7", 0x7aa2f7),
        ("#7AA2F7", 0x7aa2f7),
        ("  #7aa2f7\n", 0x7aa2f7),
        ("#fff", 0xffffff),
        ("#3d5", 0x33dd55),
        ("#000000", 0),
    ] {
        assert_eq!(Hex::read(text), Ok(Hex::new(expected)), "{text:?}");
    }
    for text in [
        "",
        "#",
        "blue",
        "7aa2f7",
        "#12",
        "#1234",
        "#12345",
        "#1234567",
        "#12345678",
        "#gggggg",
        "#12 456",
        "##123456",
        "０xffffff",
        "#ｆｆｆ",
    ] {
        assert_eq!(
            Hex::read(text),
            Err(Refusal::NotAColour(text.trim().to_string())),
            "{text:?}"
        );
    }
    assert_eq!(
        Hex::read("blue").unwrap_err().to_string(),
        "`blue` is not a colour: write it as #rrggbb."
    );
    let long = format!("#{}", "a".repeat(100));
    let said = Hex::read(&long).unwrap_err().to_string();
    assert!(said.chars().count() < 80 && said.contains('…'), "{said}");
}

/// Adjustments are per mode and are held only when they differ from the
/// preset's; the background is the one colour a mode can refuse.
#[test]
fn adjustments_are_per_mode_and_a_background_can_be_refused() {
    let blue = Hex::read("#3d59a1").unwrap();
    let look = AppearanceLook::of(ThemePreset::Lulu).with_accent(true, Some(blue));
    assert_eq!(look.adjustment(true).accent, Some(blue));
    assert_eq!(
        look.adjustment(false),
        &Adjust::default(),
        "light is untouched"
    );
    assert_eq!(look.tokens(false), Tokens::light());
    assert_ne!(look.tokens(true).accent, Tokens::dark().accent);
    assert!(look.is_adjusted());
    assert!(!look.with_accent(true, None).is_adjusted());
    let own = presets::palette(ThemePreset::Lulu, true);
    assert!(!AppearanceLook::default()
        .with_accent(true, Some(own.accent))
        .is_adjusted());
    assert!(!AppearanceLook::default()
        .with_foreground(true, Some(own.text))
        .is_adjusted());
    let light_own = presets::palette(ThemePreset::Lulu, false);
    assert!(!AppearanceLook::default()
        .with_background(false, Some(light_own.bg))
        .unwrap()
        .is_adjusted());

    let white = Hex::new(0xffffff);
    assert_eq!(
        AppearanceLook::default().with_background(true, Some(white)),
        Err(Refusal::Background { dark: true })
    );
    assert_eq!(
        AppearanceLook::default().with_background(false, Some(Hex::new(0x1a1b26))),
        Err(Refusal::Background { dark: false })
    );
    assert!(AppearanceLook::default()
        .with_background(false, Some(white))
        .is_ok());
    assert!(
        AppearanceLook::default()
            .with_background(true, None)
            .is_ok(),
        "clearing"
    );
    let said = Refusal::Background { dark: true }.to_string();
    assert!(said.starts_with("That background is too light for dark mode"));

    // A preset starts over and keeps the font; a named accent is both modes.
    let chosen = adjusted_look(ThemePreset::Lulu).with_preset(ThemePreset::Flexoki);
    assert_eq!(chosen.preset(), ThemePreset::Flexoki);
    assert!(!chosen.is_adjusted());
    assert_eq!(chosen.font(), &Font::Family("Avenir Next".into()));
    assert_eq!(
        adjusted_look(ThemePreset::Lulu).cleared().preset(),
        ThemePreset::Lulu
    );
    let teal = presets::accents(ThemePreset::Lulu)[3];
    let named = AppearanceLook::default().with_named_accent(&teal);
    assert_eq!(named.adjustment(true).accent, Some(teal.dark));
    assert_eq!(named.adjustment(false).accent, Some(teal.light));
    let first = presets::accents(ThemePreset::Lulu)[0];
    assert!(!AppearanceLook::default()
        .with_named_accent(&first)
        .is_adjusted());
}

/// The page knows when a typed colour is drawn as another: the reference
/// screen's `#3D59A1` on Tokyo Night is drawn lighter; one that reads is
/// drawn as typed.
#[test]
fn the_page_is_told_when_a_colour_was_stepped() {
    let look = AppearanceLook::of(ThemePreset::TokyoNight)
        .with_accent(true, Hex::read("#3D59A1").ok())
        .with_foreground(true, Hex::read("#ffffff").ok());
    let drawn = look.drawn(true);
    assert_eq!(drawn.accent.colour.to_string(), "#7189c9");
    assert!(drawn.accent.stepped);
    assert_eq!(drawn.foreground.colour.to_string(), "#ffffff");
    assert!(!drawn.foreground.stepped);
    assert_eq!(
        drawn.background.colour.to_string(),
        "#1a1b26",
        "the preset's"
    );
    assert!(!drawn.background.stepped);
    assert_eq!(Hex::of(look.tokens(true).accent), drawn.accent.colour);
    let light = look.drawn(false);
    assert!(!light.accent.stepped && !light.foreground.stepped);
    assert_eq!(light.accent.colour.to_string(), "#2959aa", "the preset's");
}

#[test]
fn a_colour_is_written_as_rrggbb() {
    assert_eq!(Hex::new(0x7aa2f7).to_string(), "#7aa2f7");
    assert_eq!(Hex::new(0x00000a).to_string(), "#00000a");
    assert_eq!(Hex::new(0xff12_3456), Hex::new(0x12_3456), "no alpha");
    assert_eq!(hex(Hex::new(0xff7033).colour()), "#ff7033");
}

#[test]
fn a_role_is_not_a_value() {
    let tokens = Tokens::dark();
    assert_eq!(
        tokens.of(Role::ModeBypass),
        tokens.of(Role::Err),
        "same red"
    );
    assert_ne!(Role::ModeBypass, Role::Err, "two roles");
    for role in Role::ALL {
        let _ = tokens.of(role);
    }
}

/// Every preset in both modes, in every kind of font, becomes a theme
/// gpui-kit reads: the colours the library draws, the face, the mode.
#[test]
fn both_sets_reach_gpui_kit() {
    for (preset, tokens) in every_set() {
        let config = theme_config("t", &tokens, UI_FONT, MONO_FONT);
        assert_eq!(config["colors"]["background"], hex(tokens.bg));
        assert_eq!(config["colors"]["primary.background"], hex(tokens.accent));
        assert_eq!(config["colors"]["sidebar.background"], hex(tokens.sunk));
        assert_eq!(
            config["highlight"]["editor.background"],
            hex(tokens.surface)
        );
        assert_eq!(config["font.family"], UI_FONT);
        assert_eq!(config["mono_font.family"], MONO_FONT);
        for font in [
            Font::Inter,
            Font::System,
            Font::Family("Avenir Next".into()),
        ] {
            let look = AppearanceLook::of(preset).with_font(font.clone());
            let config = config_of(&look, tokens.dark).expect("gpui-kit reads the theme");
            assert_eq!(config.font_family.as_deref(), Some(font.family()));
            assert_eq!(config.mono_font_family.as_deref(), Some(MONO_FONT));
            assert_eq!(config.mode.is_dark(), tokens.dark);
            assert_eq!(
                config.name.as_ref(),
                format!(
                    "{} {}",
                    presets::name(preset),
                    if tokens.dark { "Dark" } else { "Light" }
                )
            );
        }
    }
    assert_eq!(Font::System.family(), ".SystemUIFont");
    assert_eq!(BUNDLED_FONTS.len(), 4);
    assert!(
        BUNDLED_FONTS
            .iter()
            .all(|bundled| bundled.starts_with(b"\0\x01\0\0")),
        "TrueType"
    );
}
