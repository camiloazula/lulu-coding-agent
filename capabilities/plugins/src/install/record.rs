//! What a plugin was installed from, kept beside the check record.
//!
//! One file per plugin in
//! [`StorageDirs::plugin_installs_dir`](config::StorageDirs::plugin_installs_dir)
//! (`<home>/plugin-installs`), keyed by the plugin's folder
//! ([`crate::switch_key`]): a project plugin's record is in the user's home, so
//! a repository cannot ship one. It says where the folder came from, at which
//! commit, and what the folder hashed to then, so a change since is told.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::parts_listing::shown;
use crate::record_file;
use crate::registry::place_words;

/// The most a record may hold, in bytes; a larger file reads as no record.
const MAX_RECORD_BYTES: u64 = 64 * 1024;

/// Where a plugin's folder came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "from", rename_all = "snake_case")]
pub enum Origin {
    /// A name looked up in a registry.
    Registry { registry: String, name: String },
    /// A git repository the person named.
    Repository,
    /// A folder on this machine, copied.
    Folder { path: PathBuf },
}

impl Origin {
    /// Where a plugin came from, as one line: `owner/repo#plugin` for a
    /// registry's name (and the repository too, when the registry names
    /// another), the repository and folder of an address, or the folder
    /// copied. `url` and `subdir` are the repository's.
    pub(crate) fn words(&self, url: Option<&str>, subdir: Option<&str>) -> String {
        let repository = || {
            let place = url.map(place_words).unwrap_or_default();
            subdir.map_or_else(|| place.clone(), |subdir| format!("{place}#{subdir}"))
        };
        let words = match self {
            Self::Registry { registry, name } => {
                let listed = format!("{}#{name}", place_words(registry));
                if url.is_none_or(|url| url == registry) {
                    listed
                } else {
                    format!("{listed} (repository {})", repository())
                }
            }
            Self::Repository => repository(),
            Self::Folder { path } => format!("{} (a folder, copied)", path.display()),
        };
        shown(&words)
    }
}

/// The record of one installed plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallRecord {
    /// The plugin's folder key ([`crate::switch_key`]).
    pub plugin: String,
    /// When it was installed, in seconds since the Unix epoch.
    pub installed_at: u64,
    pub origin: Origin,
    /// The repository's address, without credentials; `None` for a folder.
    pub url: Option<String>,
    /// The plugin's folder in it.
    pub subdir: Option<String>,
    /// The tag asked for, when one was.
    pub requested: Option<String>,
    /// The commit installed; `None` for a folder.
    pub commit: Option<String>,
    /// The `plugin.json` version installed.
    pub version: Option<String>,
    /// The hash of the folder as it was installed, taken before anything of it
    /// ran ([`crate::content_hash`]).
    pub content_hash: String,
}

impl InstallRecord {
    /// The record's file in `installs_root` for `plugin`.
    #[must_use]
    pub fn path(installs_root: &Path, plugin: &str) -> PathBuf {
        installs_root.join(record_file::file_name(plugin))
    }

    /// The record of `plugin` (its folder key) in `installs_root`, or `None`
    /// when there is none, it is too large, a link, not a record, another
    /// plugin's, or names something that is no commit.
    #[must_use]
    pub fn read(installs_root: &Path, plugin: &str) -> Option<Self> {
        let record: Self = record_file::read(installs_root, plugin, MAX_RECORD_BYTES)?;
        let commit = record.commit.as_deref().is_none_or(is_commit);
        (record.plugin == plugin && commit).then_some(record)
    }

    /// Keep the record in `installs_root`, private.
    ///
    /// # Errors
    ///
    /// The folder or the file cannot be written.
    pub fn write(&self, installs_root: &Path) -> std::io::Result<()> {
        record_file::write(installs_root, &self.plugin, self)
    }

    /// Drop the record of `plugin` from `installs_root`, as its folder goes.
    pub fn forget(installs_root: &Path, plugin: &str) {
        record_file::forget(installs_root, plugin);
    }

    /// Now, as [`Self::installed_at`] says it.
    pub(crate) fn now() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs())
    }
}

/// Whether `text` is a commit's full name, of a SHA-1 or a SHA-256 repository.
fn is_commit(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests;
