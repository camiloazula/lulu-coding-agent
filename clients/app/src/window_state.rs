//! What the app keeps between launches (`app.md` §6): the window's size, the
//! review pane's width, whether it was open and on which tab, the Settings
//! window's size, whether the sidebar is shown, the workspaces that were open,
//! the ones that listed all their saved sessions, and the order the sessions
//! were dragged into. A small JSON file in the Lulu
//! home, written by the app and nothing else: the sessions themselves are the
//! memory capability's and are not in it.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::views::Tab;

/// The file's name in the Lulu home.
pub const FILE: &str = "app-state.json";

/// The window, as it was left.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowState {
    /// The window's size in pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<(f32, f32)>,
    /// The review pane's width.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane_width: Option<f32>,
    /// The review pane was open on the session in front.
    #[serde(default)]
    pub pane_open: bool,
    /// The tab the pane was on.
    #[serde(default, deserialize_with = "lenient_tab")]
    pub pane_tab: Tab,
    /// The Settings window's size in pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_size: Option<(f32, f32)>,
    /// `⌘B` hid the sidebar.
    #[serde(default)]
    pub sidebar_hidden: bool,
    /// The workspaces in the sidebar, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workspaces: Vec<PathBuf>,
    /// The workspaces whose `Show all` was chosen: they list every saved
    /// session, not the newest few.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub show_all: Vec<PathBuf>,
    /// The sessions you arranged by dragging, in the order you left them
    /// (session ids; the sidebar lists the ones not in it newest first, above
    /// these).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<String>,
}

/// A tab this build does not know (a later build's, a hand edit) is the
/// first one: the rest of the file is kept.
fn lenient_tab<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Tab, D::Error> {
    let name = String::deserialize(deserializer)?;
    Ok(serde_json::from_value(serde_json::Value::String(name)).unwrap_or_default())
}

impl WindowState {
    /// Read the state at `path`: a missing or unreadable file is a first
    /// launch, and a size that cannot be a window is dropped.
    #[must_use]
    pub fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(&text) {
            Ok(state) => state.sane(),
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "the app's state was not read");
                Self::default()
            }
        }
    }

    /// Write the state to `path`, whole or not at all.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(self)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, text)?;
        std::fs::rename(&temporary, path)
    }

    /// The state with every figure a window could not have taken away.
    #[must_use]
    fn sane(mut self) -> Self {
        let usable = |figure: f32| figure.is_finite() && figure > 0.;
        if self
            .size
            .is_some_and(|(width, height)| !usable(width) || !usable(height))
        {
            self.size = None;
        }
        if self
            .settings_size
            .is_some_and(|(width, height)| !usable(width) || !usable(height))
        {
            self.settings_size = None;
        }
        if self.pane_width.is_some_and(|width| !usable(width)) {
            self.pane_width = None;
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_saved_is_what_the_next_launch_reads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let state = WindowState {
            size: Some((1440., 900.)),
            pane_width: Some(512.),
            pane_open: true,
            pane_tab: Tab::Changes,
            settings_size: Some((1100., 760.)),
            sidebar_hidden: true,
            workspaces: vec![PathBuf::from("/a"), PathBuf::from("/b")],
            show_all: vec![PathBuf::from("/b")],
            order: vec!["s-2".to_string(), "s-1".to_string()],
        };
        state.save(&path).unwrap();
        assert_eq!(WindowState::load(&path), state);
        assert!(!dir.path().join("app-state.json.tmp").exists());
    }

    #[test]
    fn a_tab_this_build_does_not_know_costs_only_the_tab() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(
            &path,
            r#"{"size":[1200.0,800.0],"pane_open":true,"pane_tab":"files","workspaces":["/a"]}"#,
        )
        .unwrap();
        let state = WindowState::load(&path);
        assert_eq!(state.pane_tab, Tab::Steps);
        assert!(state.pane_open);
        assert_eq!(state.size, Some((1200., 800.)));
        assert_eq!(state.workspaces, [PathBuf::from("/a")]);
    }

    #[test]
    fn a_missing_or_broken_file_is_a_first_launch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        assert_eq!(WindowState::load(&path), WindowState::default());
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(WindowState::load(&path), WindowState::default());
    }

    #[test]
    fn a_size_a_window_cannot_have_is_dropped_and_the_rest_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(
            &path,
            r#"{"size":[0.0,900.0],"pane_width":-3.0,"settings_size":[800.0,0.0],"pane_open":true,"pane_tab":"changes","sidebar_hidden":true,"workspaces":["/a"]}"#,
        )
        .unwrap();
        let state = WindowState::load(&path);
        assert_eq!(state.size, None);
        assert_eq!(state.pane_width, None);
        assert_eq!(state.settings_size, None);
        assert!(state.pane_open);
        assert_eq!(state.pane_tab, Tab::Changes);
        assert!(state.sidebar_hidden);
        assert_eq!(state.workspaces, [PathBuf::from("/a")]);
        assert!(state.order.is_empty(), "a file from before has no order");
        assert!(
            state.show_all.is_empty(),
            "a file from before lists the newest few of every workspace"
        );
    }
}
