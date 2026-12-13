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
mod tests;
