//! The `app` section: the editor, notifications, the appearance and font size, presets.

#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;

#[test]
fn unset_means_the_default_editor_notifications_on_and_no_sound() {
    let app = AppSettings::default();
    assert_eq!(app.editor(), None);
    assert!(app.notifications());
    assert!(!app.sound());
    assert!(app.is_unset());
}

#[test]
fn a_blank_editor_is_none_and_a_set_one_is_trimmed() {
    let blank = AppSettings {
        editor: Some("  ".to_string()),
        ..AppSettings::default()
    };
    assert_eq!(blank.editor(), None);
    let zed = AppSettings {
        editor: Some(" Zed ".to_string()),
        ..AppSettings::default()
    };
    assert_eq!(zed.editor(), Some("Zed"));
}

#[test]
fn the_section_reads_and_writes_as_app() {
    let yaml = "app:\n  editor: Zed\n  notifications: false\n  sound: true\n";
    let cfg: crate::schema::Config = serde_yaml::from_str(yaml).unwrap();
    assert_eq!(cfg.app.editor(), Some("Zed"));
    assert!(!cfg.app.notifications());
    assert!(cfg.app.sound());
    let written = serde_yaml::to_string(&cfg).unwrap();
    assert!(written.contains("editor: Zed"), "{written}");
}

fn read(yaml: &str) -> Result<crate::schema::Config, serde_yaml::Error> {
    serde_yaml::from_str(yaml)
}

#[test]
fn the_appearance_reads_and_writes_as_yaml() {
    let yaml = "app:\n  appearance:\n    preset: lulu\n    font: system\n    dark:\n      accent: \"#3d59a1\"\n      background: \"#1a1b26\"\n    light:\n      foreground: \"#343b58\"\n";
    let cfg = read(yaml).unwrap();
    let appearance = cfg.app.appearance.clone().expect("appearance");
    assert_eq!(appearance.preset, Some(ThemePreset::Lulu));
    assert_eq!(appearance.font.as_deref(), Some("system"));
    assert_eq!(appearance.dark.accent.as_deref(), Some("#3d59a1"));
    assert_eq!(appearance.dark.background.as_deref(), Some("#1a1b26"));
    assert_eq!(appearance.dark.foreground, None);
    assert_eq!(appearance.light.foreground.as_deref(), Some("#343b58"));
    assert!(appearance.light.accent.is_none());
    let written = serde_yaml::to_string(&cfg).unwrap();
    assert_eq!(read(&written).unwrap().app, cfg.app, "{written}");
    assert!(written.contains("preset: lulu"), "{written}");
    assert!(!written.contains("light:\n      accent"), "{written}");
}

#[test]
fn an_unset_appearance_writes_nothing() {
    let cfg = read("app:\n  editor: Zed\n").unwrap();
    assert_eq!(cfg.app.appearance, None);
    let written = serde_yaml::to_string(&cfg).unwrap();
    assert!(!written.contains("appearance"), "{written}");
    let none = serde_yaml::to_string(&crate::schema::Config::default()).unwrap();
    assert!(!none.contains("appearance"), "{none}");
    // Present but empty keeps what the person wrote, with no empty modes.
    let empty = read("app:\n  appearance: {}\n").unwrap();
    assert_eq!(empty.app.appearance, Some(AppearanceSettings::default()));
    let written = serde_yaml::to_string(&empty).unwrap();
    assert!(!written.contains("dark"), "{written}");
    assert!(!written.contains("light"), "{written}");
}

#[test]
fn the_font_size_reads_and_writes_as_yaml() {
    let cfg = read("app:\n  appearance:\n    font_size: 16\n").unwrap();
    let appearance = cfg.app.appearance.clone().expect("appearance");
    assert_eq!(appearance.font_size, Some(16));
    let written = serde_yaml::to_string(&cfg).unwrap();
    assert!(written.contains("font_size: 16"), "{written}");
    assert_eq!(read(&written).unwrap().app, cfg.app, "{written}");
}

#[test]
fn an_unset_font_size_writes_nothing() {
    let cfg = read("app:\n  appearance:\n    font: system\n").unwrap();
    assert_eq!(cfg.app.appearance.as_ref().and_then(|a| a.font_size), None);
    let written = serde_yaml::to_string(&cfg).unwrap();
    assert!(!written.contains("font_size"), "{written}");
}

#[test]
fn an_unknown_preset_fails_to_parse() {
    let err = read("app:\n  appearance:\n    preset: gruvbox\n").unwrap_err();
    assert!(err.to_string().contains("gruvbox"), "{err}");
}

#[test]
fn every_preset_is_listed_once_and_the_first_is_the_default() {
    assert_eq!(ThemePreset::ALL[0], ThemePreset::default());
    for (at, preset) in ThemePreset::ALL.iter().enumerate() {
        assert!(!ThemePreset::ALL[at + 1..].contains(preset), "{preset:?}");
    }
}
