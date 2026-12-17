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
mod tests;
