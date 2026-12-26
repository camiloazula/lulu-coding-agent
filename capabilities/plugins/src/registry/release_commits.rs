//! The commit each release of a registry's plugins is (`pins.json`), and what
//! a name resolves to with it.
//!
//! ```json
//! {
//!   "version": 1,
//!   "commits": {
//!     "lulu-chrome": { "0.4.0": "98b9d7a3c991cdff360b146cdb2f7b0fe23e8f59" }
//!   }
//! }
//! ```
//!
//! A tag can be moved to other content and a branch moves by itself; a commit
//! cannot. A registry that has this file is installed from by commit only: a
//! release it lists with no commit is not installed, and a file that cannot be
//! read is an error, never a fall back to the tags.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::Path;

use serde::Deserialize;

use super::{Index, IndexEntry, RegistryError};
use crate::sheet::one_line;
use crate::source::{shown_address, GitRules, Transport};

/// The file, at the registry's root.
const COMMITS_FILE: &str = "pins.json";
/// The most a `pins.json` may hold.
pub(super) const MAX_COMMITS_BYTES: u64 = 4 * 1024 * 1024;
/// The format this build reads.
pub const COMMITS_VERSION: u32 = 1;
/// The length of a commit's full name.
const COMMIT_LENGTH: usize = 40;

/// The commit of each release, by plugin and version.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReleaseCommits {
    commits: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Deserialize)]
struct RawVersion {
    version: u32,
}

/// Fields this lulu does not know are passed over; the shape of the ones it
/// reads is strict.
#[derive(Deserialize)]
struct RawCommits {
    commits: BTreeMap<String, BTreeMap<String, String>>,
}

impl ReleaseCommits {
    /// Read `text` as the file.
    ///
    /// # Errors
    ///
    /// It is not JSON of this shape, has another `version`, or gives a release
    /// something that is not a full commit.
    pub fn parse(text: &str) -> Result<Self, RegistryError> {
        let not_commits = |error| RegistryError::NotCommits { error };
        let RawVersion { version } = serde_json::from_str(text).map_err(not_commits)?;
        if version != COMMITS_VERSION {
            return Err(RegistryError::CommitsVersion { version });
        }
        let RawCommits { mut commits } = serde_json::from_str(text).map_err(not_commits)?;
        for (name, versions) in &mut commits {
            for (version, commit) in versions {
                if commit.len() != COMMIT_LENGTH
                    || !commit.bytes().all(|byte| byte.is_ascii_hexdigit())
                {
                    return Err(RegistryError::NotCommit {
                        name: one_line(name),
                        version: one_line(version),
                        commit: one_line(commit),
                    });
                }
                commit.make_ascii_lowercase();
            }
        }
        Ok(Self { commits })
    }

    /// The commit of the release `version` of `name`.
    #[must_use]
    pub fn of(&self, name: &str, version: &str) -> Option<&str> {
        self.commits.get(name)?.get(version).map(String::as_str)
    }
}

/// The commits of the registry checked out at `checkout`: `None` only when the
/// file is not there.
///
/// # Errors
///
/// The file is there and cannot be read: a link, too large, not this shape.
pub(super) fn read_commits(checkout: &Path) -> Result<Option<ReleaseCommits>, RegistryError> {
    let unreadable = |error| RegistryError::CommitsUnreadable { error };
    match std::fs::symlink_metadata(checkout.join(COMMITS_FILE)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(unreadable(error)),
        Ok(_) => {}
    }
    let file = capabilities_core::workspace_fs::open_file_nofollow(
        checkout,
        Path::new(COMMITS_FILE),
        "registry",
    )
    .map_err(unreadable)?;
    let mut text = String::new();
    file.take(MAX_COMMITS_BYTES + 1)
        .read_to_string(&mut text)
        .map_err(unreadable)?;
    if text.len() as u64 > MAX_COMMITS_BYTES {
        return Err(RegistryError::CommitsTooLarge);
    }
    ReleaseCommits::parse(&text).map(Some)
}

/// What of a repository a name is installed from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Release {
    /// The commit the registry gives the release.
    Pinned { version: String, commit: String },
    /// The release's tag, in a registry that gives no commits.
    Tagged { version: String, tag: String },
    /// The default branch: the registry lists no release.
    DefaultBranch,
}

impl Release {
    /// The version the plugin fetched must say it is.
    #[must_use]
    pub fn version(&self) -> Option<&str> {
        match self {
            Self::Pinned { version, .. } | Self::Tagged { version, .. } => Some(version),
            Self::DefaultBranch => None,
        }
    }
}

/// Where a name is installed from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseSource {
    /// The repository's address.
    pub url: String,
    /// The plugin's folder in it; `None`: the repository's root.
    pub subdir: Option<String>,
    pub release: Release,
    /// What git may do to fetch it.
    pub rules: GitRules,
}

/// A registry as it was fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedRegistry {
    pub index: Index,
    /// `None` when the registry has no `pins.json`.
    pub commits: Option<ReleaseCommits>,
    /// The registry's own address.
    pub address: String,
    /// What git was let do to fetch it from there.
    pub rules: GitRules,
}

impl FetchedRegistry {
    /// Where `name` is installed from. `tag` is the text after `@`, as
    /// written: a release the registry lists, with or without a leading `v`;
    /// `None` is its latest.
    ///
    /// # Errors
    ///
    /// The registry does not list the plugin or the release, gives the release
    /// no commit, or names a repository that is fetched over a transport a
    /// registry's plugin does not come by.
    pub fn release_of(
        &self,
        name: &str,
        tag: Option<&str>,
    ) -> Result<ReleaseSource, RegistryError> {
        let entry = self
            .index
            .plugins
            .get(name)
            .ok_or_else(|| RegistryError::Unlisted {
                name: one_line(name),
            })?;
        let (url, subdir, rules) = self.repository_of(name, entry)?;
        let listed = match tag {
            Some(tag) => {
                let wanted = tag.strip_prefix('v').unwrap_or(tag);
                let listed = entry.versions.iter().find(|version| *version == wanted);
                Some(listed.ok_or_else(|| RegistryError::UnlistedVersion {
                    name: one_line(name),
                    tag: one_line(tag),
                    hint: one_line(&format!(
                        "{}#{}@{tag}",
                        shown_address(&url),
                        subdir.as_deref().unwrap_or_default()
                    )),
                })?)
            }
            // A list with no semantic version in it still lists releases: the
            // first is taken, never the default branch.
            None => entry
                .latest()
                .and_then(|latest| entry.versions.iter().find(|version| *version == latest))
                .or_else(|| entry.versions.first()),
        };
        let release = match (listed, &self.commits) {
            (None, _) => Release::DefaultBranch,
            (Some(version), Some(commits)) => Release::Pinned {
                version: version.clone(),
                commit: commits
                    .of(name, version)
                    .ok_or_else(|| RegistryError::Unpinned {
                        name: one_line(name),
                        version: one_line(version),
                    })?
                    .to_owned(),
            },
            (Some(version), None) => Release::Tagged {
                version: version.clone(),
                tag: format!("{name}/v{}", version.strip_prefix('v').unwrap_or(version)),
            },
        };
        Ok(ReleaseSource {
            url,
            subdir,
            release,
            rules,
        })
    }

    /// The repository `entry` is in, its folder there, and what git may do to
    /// fetch it. Without a `repository` it is the registry's own, fetched as
    /// the address the person gave. One the index names must be an
    /// authenticated host, or a folder of this machine when the registry is
    /// one.
    fn repository_of(
        &self,
        name: &str,
        entry: &IndexEntry,
    ) -> Result<(String, Option<String>, GitRules), RegistryError> {
        let Some(url) = &entry.repository else {
            let subdir = entry.subdir.clone().unwrap_or_else(|| name.to_owned());
            return Ok((self.address.clone(), Some(subdir), self.rules));
        };
        let refused = |transport: Transport| RegistryError::Transport {
            name: one_line(name),
            url: shown_address(url),
            transport: transport.as_str(),
        };
        let rules = match Transport::of(url) {
            Transport::Https | Transport::Ssh => GitRules::LISTED,
            Transport::File if Transport::of(&self.address) != Transport::File => {
                return Err(RegistryError::LocalFromRemote {
                    name: one_line(name),
                    url: shown_address(url),
                });
            }
            Transport::File if url.starts_with("file://") || Path::new(url).is_absolute() => {
                GitRules::LISTED_LOCAL
            }
            other => return Err(refused(other)),
        };
        Ok((url.clone(), entry.subdir.clone(), rules))
    }
}

#[cfg(test)]
mod tests;
