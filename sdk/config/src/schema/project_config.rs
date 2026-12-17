//! One project of the user's config: its name, its folders and whose guide
//! files it reads.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use super::{guides, GuideScope};

/// One project of [`Config::projects`](super::Config::projects): what the user
/// calls it and its folders, absolute, the first the primary. Kept as written: `agent::project` decides
/// which entries it can use and says why it skips the others.
///
/// A missing or null `name` or `folders` reads as empty, never as an error: one
/// half-written entry must not make the whole file unreadable (the loader would
/// then run on the defaults, without the user's providers). The entry is skipped,
/// and said so, instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectConfig {
    #[serde(default, deserialize_with = "null_is_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_is_default")]
    pub folders: Vec<PathBuf>,
    /// Whose guide files (`AGENTS.md`, `CLAUDE.md`) the session names and
    /// requires read: the primary's alone when unset, or every folder's
    /// (`guides: all`). Read it with [`ProjectConfig::guide_scope`]. Part of
    /// the user's record like the folders: a repository's file cannot set it
    /// (the project merge drops `projects` whole), and a save keeps it.
    #[serde(
        default,
        deserialize_with = "guides::lenient_scope",
        skip_serializing_if = "Option::is_none"
    )]
    pub guides: Option<GuideScope>,
}

impl ProjectConfig {
    /// The scope of the guide files the project's sessions name and require
    /// read: [`GuideScope::Primary`] unless `guides` says otherwise.
    #[must_use]
    pub fn guide_scope(&self) -> GuideScope {
        self.guides.unwrap_or_default()
    }
}

/// A value that may be written as `null` (`folders:` with nothing after it):
/// the type's default then.
fn null_is_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Option::unwrap_or_default)
}
