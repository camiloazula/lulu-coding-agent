//! What the app keeps between launches (`app.md` §6): the window's size, the
//! review pane's width, whether it was open and on which tab, whether the
//! sidebar is shown, the workspaces that were open, which of them were
//! collapsed, whether the Pinned section was, and how the sidebar groups the
//! sessions (by workspace or by time). A small JSON file in the Lulu home,
//! written by the app and nothing else: the sessions themselves are the memory capability's
//! and are not in it, and neither is how they are arranged (the list is by
//! last activity, the fold is closed at each launch).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::directory::GroupBy;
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
    /// `⌘B` hid the sidebar.
    #[serde(default)]
    pub sidebar_hidden: bool,
    /// The sidebar's width as its edge was left; none is the default width.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidebar_width: Option<f32>,
    /// The workspaces in the sidebar, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workspaces: Vec<PathBuf>,
    /// The workspaces that were collapsed (header alone, no rows), by path as
    /// `workspaces` keeps them.
    #[serde(
        default,
        deserialize_with = "lenient_paths",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub collapsed: Vec<PathBuf>,
    /// The sidebar's Pinned section was collapsed to its heading.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned_collapsed: bool,
    /// How the sidebar groups the sessions: by workspace or by time.
    #[serde(
        default,
        deserialize_with = "lenient_group_by",
        skip_serializing_if = "is_default_group"
    )]
    pub group_by: GroupBy,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if hands the field by reference"
)]
fn is_default_group(by: &GroupBy) -> bool {
    *by == GroupBy::default()
}

/// A grouping this build does not know (a later build's, a hand edit) is the
/// default, by workspace: the rest of the file is kept.
fn lenient_group_by<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<GroupBy, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

/// A list of paths this build cannot read (a hand edit) is none: the rest of the
/// file is kept.
fn lenient_paths<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<PathBuf>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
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
        if self.pane_width.is_some_and(|width| !usable(width)) {
            self.pane_width = None;
        }
        if self.sidebar_width.is_some_and(|width| !usable(width)) {
            self.sidebar_width = None;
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
            sidebar_hidden: true,
            sidebar_width: Some(320.),
            workspaces: vec![PathBuf::from("/a"), PathBuf::from("/b")],
            collapsed: vec![PathBuf::from("/b")],
            pinned_collapsed: true,
            group_by: GroupBy::Time,
        };
        state.save(&path).unwrap();
        assert_eq!(WindowState::load(&path), state);
        assert!(!dir.path().join("app-state.json.tmp").exists());
    }

    #[test]
    fn the_terminal_tab_is_kept_by_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(
            &path,
            r#"{"pane_open":true,"pane_tab":"terminal","workspaces":["/a"]}"#,
        )
        .unwrap();
        let state = WindowState::load(&path);
        assert_eq!(state.pane_tab, Tab::Terminal);
        state.save(&path).unwrap();
        assert_eq!(WindowState::load(&path).pane_tab, Tab::Terminal);
    }

    #[test]
    fn a_tab_this_build_does_not_know_costs_only_the_tab() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(
            &path,
            r#"{"size":[1200.0,800.0],"pane_open":true,"pane_tab":"timeline","workspaces":["/a"]}"#,
        )
        .unwrap();
        let state = WindowState::load(&path);
        assert_eq!(state.pane_tab, Tab::Steps);
        assert!(state.pane_open);
        assert_eq!(state.size, Some((1200., 800.)));
        assert_eq!(state.workspaces, [PathBuf::from("/a")]);
    }

    #[test]
    fn the_grouping_is_kept_and_one_this_build_does_not_know_costs_only_the_grouping() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(&path, r#"{"workspaces":["/a"],"group_by":"time"}"#).unwrap();
        assert_eq!(WindowState::load(&path).group_by, GroupBy::Time);
        for unknown in [r#""project""#, "3", "null", r#""""#] {
            std::fs::write(
                &path,
                format!(r#"{{"pane_open":true,"group_by":{unknown},"workspaces":["/a"]}}"#),
            )
            .unwrap();
            let state = WindowState::load(&path);
            assert_eq!(state.group_by, GroupBy::Workspace, "{unknown}");
            assert!(state.pane_open, "the rest is kept: {unknown}");
            assert_eq!(state.workspaces, [PathBuf::from("/a")]);
        }
        // Absent, it is the default, which is not written.
        std::fs::write(&path, r#"{"workspaces":["/a"]}"#).unwrap();
        let state = WindowState::load(&path);
        assert_eq!(state.group_by, GroupBy::Workspace);
        state.save(&path).unwrap();
        assert!(!std::fs::read_to_string(&path).unwrap().contains("group_by"));
    }

    #[test]
    fn a_collapsed_pinned_section_is_kept_and_an_open_one_is_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(&path, r#"{"workspaces":["/a"],"pinned_collapsed":true}"#).unwrap();
        let mut state = WindowState::load(&path);
        assert!(state.pinned_collapsed);
        state.pinned_collapsed = false;
        state.save(&path).unwrap();
        assert!(!std::fs::read_to_string(&path).unwrap().contains("pinned"));
        assert!(!WindowState::load(&path).pinned_collapsed);
    }

    #[test]
    fn the_collapsed_workspaces_are_kept_and_an_empty_list_is_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(&path, r#"{"workspaces":["/a","/b"],"collapsed":["/b"]}"#).unwrap();
        let state = WindowState::load(&path);
        assert_eq!(state.collapsed, [PathBuf::from("/b")]);
        state.save(&path).unwrap();
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .contains("collapsed"));
        // What cannot be a list of paths is none, and the rest is kept.
        std::fs::write(&path, r#"{"workspaces":["/a"],"collapsed":"oops"}"#).unwrap();
        let state = WindowState::load(&path);
        assert_eq!(state.workspaces, [PathBuf::from("/a")]);
        assert!(state.collapsed.is_empty());
        // Absent, it is empty, and an empty list is not written.
        std::fs::write(&path, r#"{"workspaces":["/a"]}"#).unwrap();
        let state = WindowState::load(&path);
        assert!(state.collapsed.is_empty());
        state.save(&path).unwrap();
        assert!(!std::fs::read_to_string(&path)
            .unwrap()
            .contains("collapsed"));
    }

    #[test]
    fn the_keys_an_earlier_build_kept_are_read_and_not_written_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(
            &path,
            r#"{"workspaces":["/a"],"show_all":["/a"],"order":["s-2","s-1"],"settings_size":[1100.0,760.0]}"#,
        )
        .unwrap();
        let state = WindowState::load(&path);
        assert_eq!(state.workspaces, [PathBuf::from("/a")]);
        state.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("show_all")
                && !text.contains("order")
                && !text.contains("settings_size"),
            "the file has none of these keys any more: {text}"
        );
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
            r#"{"size":[0.0,900.0],"pane_width":-3.0,"pane_open":true,"pane_tab":"changes","sidebar_hidden":true,"sidebar_width":0.0,"workspaces":["/a"]}"#,
        )
        .unwrap();
        let state = WindowState::load(&path);
        assert_eq!(state.size, None);
        assert_eq!(state.pane_width, None);
        assert_eq!(state.sidebar_width, None);
        assert!(state.pane_open);
        assert_eq!(state.pane_tab, Tab::Changes);
        assert!(state.sidebar_hidden);
        assert_eq!(state.workspaces, [PathBuf::from("/a")]);
    }
}
