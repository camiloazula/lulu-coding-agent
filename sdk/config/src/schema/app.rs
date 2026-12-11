use serde::{Deserialize, Serialize};

/// What the desktop app is told about the person's machine (`app:` in the
/// config): the editor a path opens in, what the system is told when a
/// turn finishes or a question waits while the window is not in front, and the
/// window's look.
///
/// Like the other sections, every field is `Option` so an unset value is
/// omitted from the file; read the effective value with the accessors. The
/// section is the user's own: a repository's config cannot choose the program
/// a path opens in (the project merge drops it), as it cannot choose the
/// program an MCP server launches.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    /// The application a path opens in: its name (`Zed`, `Visual Studio
    /// Code`) or the path of its bundle. Unset opens the default text editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor: Option<String>,
    /// Whether a finished turn or a waiting question posts a notification
    /// while the window is not in front. On unless set off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notifications: Option<bool>,
    /// Whether a notification makes a sound. Off unless set on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound: Option<bool>,
    /// The window's look: a colour preset, a font and colour adjustments. Unset
    /// is the default look, and writes nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<AppearanceSettings>,
}

/// `app.appearance`: the desktop app's look. Colours are `#rrggbb` text the
/// app reads; one it cannot use is dropped there, never here. The colour mode
/// (light, dark or the system's) is `ui.theme`, which the terminal reads too.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppearanceSettings {
    /// The colours the window starts from. Unset is `lulu`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<ThemePreset>,
    /// The window's font: `system`, or an installed family. Unset is Inter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// The Body text size in pixels, 13 to 17. Unset is 14.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<u32>,
    /// The adjustments made to the preset in dark mode.
    #[serde(default, skip_serializing_if = "ColourSettings::is_unset")]
    pub dark: ColourSettings,
    /// The adjustments made to the preset in light mode.
    #[serde(default, skip_serializing_if = "ColourSettings::is_unset")]
    pub light: ColourSettings,
}

/// A colour preset of the desktop app. `ALL` lists every one, in the order the
/// app offers them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemePreset {
    /// lulu's own colours.
    #[default]
    Lulu,
    /// Tokyo Night's colours (the Tokyo Night and Tokyo Night Light themes).
    TokyoNight,
    /// Catppuccin's colours (Mocha and Latte).
    Catppuccin,
    /// Flexoki's colours (Dark and Light).
    Flexoki,
}

impl ThemePreset {
    /// Every preset, in the order the app offers them; the first is the default.
    pub const ALL: [Self; 4] = [
        Self::Lulu,
        Self::TokyoNight,
        Self::Catppuccin,
        Self::Flexoki,
    ];
}

/// The adjustments to one colour mode of a preset, each `#rrggbb` text. Unset
/// keeps the preset's own colour.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColourSettings {
    /// Links, the send button and the meter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// The colour behind the app's content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    /// The main text colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground: Option<String>,
}

impl ColourSettings {
    /// Whether nothing is adjusted.
    #[must_use]
    pub fn is_unset(&self) -> bool {
        self == &Self::default()
    }
}

impl AppSettings {
    /// The editor to open a path in, `None` for the default text editor. A
    /// blank value is none.
    #[must_use]
    pub fn editor(&self) -> Option<&str> {
        self.editor
            .as_deref()
            .map(str::trim)
            .filter(|editor| !editor.is_empty())
    }

    /// Effective notifications flag: on when unset.
    #[must_use]
    pub fn notifications(&self) -> bool {
        self.notifications.unwrap_or(true)
    }

    /// Effective sound flag: off when unset.
    #[must_use]
    pub fn sound(&self) -> bool {
        self.sound.unwrap_or(false)
    }

    /// Whether the section sets nothing.
    #[must_use]
    pub fn is_unset(&self) -> bool {
        self == &Self::default()
    }
}

#[cfg(test)]
mod tests {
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
}
