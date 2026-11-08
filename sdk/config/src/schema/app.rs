use serde::{Deserialize, Serialize};

/// What the desktop app is told about the person's machine (`app:` in the
/// config): the editor a path opens in, and what the system is told when a
/// turn finishes or a question waits while the window is not in front.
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
}
