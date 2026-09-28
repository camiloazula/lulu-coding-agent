use serde::{Deserialize, Serialize};

/// Which colour theme the terminal UI draws with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    /// Ask the terminal for its background (OSC 11) and pick dark or light.
    #[default]
    Auto,
    Dark,
    Light,
}

/// The colours diffs are drawn in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DiffPalette {
    /// Green for added lines, red for removed ones.
    #[default]
    Standard,
    /// Blue for added lines, orange for removed ones.
    ColourBlindSafe,
}

/// Terminal UI appearance (`ui:` in the config). Like the other sections,
/// every field is `Option` so an unset value is omitted from the file and a
/// project overlay can re-assert a default; read the effective value with
/// the accessors.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UiSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<ThemeChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_palette: Option<DiffPalette>,
}

impl UiSettings {
    /// Effective theme - [`ThemeChoice::Auto`] when unset.
    #[must_use]
    pub fn theme(&self) -> ThemeChoice {
        self.theme.unwrap_or_default()
    }

    /// Effective diff palette - [`DiffPalette::Standard`] when unset.
    #[must_use]
    pub fn diff_palette(&self) -> DiffPalette {
        self.diff_palette.unwrap_or_default()
    }
}
