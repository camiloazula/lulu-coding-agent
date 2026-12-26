//! The plugin registry: a git repository with an `index.json` at its root.
//!
//! `lulu plugin add <name>` and `lulu plugin search` read the index; the
//! repository is fetched with the user's own git and credentials, so a private
//! registry works. The official one is
//! `camiloazula/lulu-coding-agents-plugins` ([`crate::DEFAULT_REGISTRY`]);
//! `capabilities.plugins.configurations.registry` names another.
//!
//! ```json
//! {
//!   "version": 1,
//!   "plugins": {
//!     "lulu-chrome": {
//!       "description": "Drive the user's Chrome through its MCP server.",
//!       "repository": "https://github.com/me/plugins.git",
//!       "subdir": "plugins/lulu-chrome",
//!       "versions": ["0.1.0", "0.2.0"],
//!       "hooks": ["before_tool_egress"],
//!       "language": "typescript"
//!     }
//!   }
//! }
//! ```
//!
//! `repository` is where the plugin is; without it the plugin is in the
//! registry's own repository. `subdir` is the plugin's folder in it; without
//! it a plugin in the registry's own repository is in a folder of its name and
//! a plugin in another repository is that repository's root. `versions` are
//! the releases, each tagged `<name>/v<version>` in that repository. All the
//! other fields are shown by `search` and nothing else.
//!
//! The registry's `pins.json`, when it has one, gives the commit of each
//! release, and that commit is what is installed
//! ([`ReleaseCommits`]).
//!
//! The reading is strict: an unknown field, a `subdir` that leaves the
//! repository or an address that starts with `-` refuses the whole index, so
//! a typo never installs the wrong folder. A new field needs a new `version`.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::Path;

use serde::Deserialize;

use crate::install::semver::Version;
use crate::manifest::valid_name;
use crate::source::{
    clone_shallow, plain_subdir, shown_address, without_credentials, GitRules, SourceError,
};

mod release_commits;
pub use release_commits::{
    FetchedRegistry, Release, ReleaseCommits, ReleaseSource, COMMITS_VERSION,
};

/// The most an `index.json` may hold.
const MAX_INDEX_BYTES: u64 = 4 * 1024 * 1024;
/// The index format this build reads.
pub const INDEX_VERSION: u32 = 1;

/// One plugin the registry lists.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexEntry {
    #[serde(default)]
    pub description: String,
    /// The repository the plugin is in; `None`: the registry's own.
    #[serde(default)]
    pub repository: Option<String>,
    /// The plugin's folder in that repository.
    #[serde(default)]
    pub subdir: Option<String>,
    /// Released versions, as `<name>/v<version>` tags.
    #[serde(default)]
    pub versions: Vec<String>,
    /// The hook points the plugin declares.
    #[serde(default)]
    pub hooks: Vec<String>,
    /// The language its hooks are written in.
    #[serde(default)]
    pub language: Option<String>,
}

impl IndexEntry {
    /// The greatest of the listed versions that is a `SemVer`.
    #[must_use]
    pub fn latest(&self) -> Option<&str> {
        self.versions
            .iter()
            .filter_map(|text| Version::parse(text).map(|parsed| (parsed, text.as_str())))
            .max_by(|left, right| left.0.cmp(&right.0))
            .map(|(_, text)| text)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawIndex {
    version: u32,
    plugins: BTreeMap<String, IndexEntry>,
}

/// A parsed `index.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Index {
    pub plugins: BTreeMap<String, IndexEntry>,
}

impl Index {
    /// Read `text` as an index.
    ///
    /// # Errors
    ///
    /// It is not JSON of this shape, has another `version`, or lists a plugin
    /// by a name that is not a plugin name.
    pub fn parse(text: &str) -> Result<Self, RegistryError> {
        let raw: RawIndex =
            serde_json::from_str(text).map_err(|error| RegistryError::NotIndex { error })?;
        if raw.version != INDEX_VERSION {
            return Err(RegistryError::Version {
                version: raw.version,
            });
        }
        if let Some(name) = raw.plugins.keys().find(|name| !valid_name(name)) {
            return Err(RegistryError::NotName { name: name.clone() });
        }
        for (name, entry) in &raw.plugins {
            if let Some(url) = &entry.repository {
                if url.trim().is_empty() || url.starts_with('-') {
                    return Err(RegistryError::Repository {
                        name: name.clone(),
                        url: shown_address(url),
                    });
                }
            }
            if let Some(dir) = &entry.subdir {
                if !plain_subdir(dir) {
                    return Err(RegistryError::Subdir {
                        name: name.clone(),
                        dir: dir.clone(),
                    });
                }
            }
        }
        Ok(Self {
            plugins: raw.plugins,
        })
    }

    /// The plugins whose name, description, hooks or language hold every one
    /// of `words` (any case), by name.
    #[must_use]
    pub fn search<'a>(&'a self, words: &[String]) -> Vec<(&'a str, &'a IndexEntry)> {
        let words: Vec<String> = words.iter().map(|word| word.to_lowercase()).collect();
        self.plugins
            .iter()
            .filter(|(name, entry)| {
                let haystack = format!(
                    "{name} {} {} {}",
                    entry.description,
                    entry.hooks.join(" "),
                    entry.language.as_deref().unwrap_or_default()
                )
                .to_lowercase();
                words.iter().all(|word| haystack.contains(word.as_str()))
            })
            .map(|(name, entry)| (name.as_str(), entry))
            .collect()
    }
}

/// One line a match prints: name, latest version, language, hooks and what it
/// says it is.
#[must_use]
pub fn search_line(name: &str, entry: &IndexEntry) -> String {
    let none = "-".to_owned();
    let hooks = if entry.hooks.is_empty() {
        none.clone()
    } else {
        entry.hooks.join(",")
    };
    format!(
        "{name}  {}  hooks: {hooks}  language: {}  {}",
        entry.latest().unwrap_or("-"),
        entry.language.clone().unwrap_or(none),
        entry.description
    )
}

/// Where a plugin's bytes come from, as a person reads it before trusting
/// them: `owner/name` for GitHub over an authenticated transport, else the
/// whole address, so no other host passes for it.
pub(crate) fn place_words(url: &str) -> String {
    let shown = without_credentials(url.trim());
    let hosted = [
        "https://github.com/",
        "ssh://github.com/",
        "git@github.com:",
    ];
    if hosted.iter().any(|host| shown.starts_with(host)) {
        return label(&shown);
    }
    shown
}

/// The registry as a person reads it: `owner/name` for a hosted git address
/// (`https://github.com/camiloazula/lulu-coding-agents-plugins.git`), else the
/// address as written.
#[must_use]
pub fn label(url: &str) -> String {
    let url = without_credentials(url.trim());
    let url = url.trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    let path = match url.split_once("://") {
        Some((_, rest)) => rest.split_once('/').map(|(_, path)| path),
        None => url.split_once(':').map(|(_, path)| path),
    };
    match path {
        Some(path) if path.matches('/').count() == 1 && !path.starts_with('/') => path.to_owned(),
        _ => url.to_owned(),
    }
}

/// Fetch the registry at `url` into `scratch` (a folder that does not exist
/// yet) and read its index and its release commits.
///
/// # Errors
///
/// The clone failed, there is no `index.json` (or it is a link or too large),
/// it is not an index, or `pins.json` is there and cannot be read.
pub fn fetch(url: &str, scratch: &Path) -> Result<FetchedRegistry, RegistryError> {
    let rules = GitRules::typed(url, scratch);
    clone_shallow(url, None, scratch, rules)?;
    let file = capabilities_core::workspace_fs::open_file_nofollow(
        scratch,
        Path::new("index.json"),
        "registry",
    )
    .map_err(|error| RegistryError::NoIndex {
        url: shown_address(url),
        error,
    })?;
    let mut text = String::new();
    file.take(MAX_INDEX_BYTES + 1)
        .read_to_string(&mut text)
        .map_err(|error| RegistryError::Unreadable { error })?;
    if text.len() as u64 > MAX_INDEX_BYTES {
        return Err(RegistryError::TooLarge);
    }
    Ok(FetchedRegistry {
        index: Index::parse(&text)?,
        commits: release_commits::read_commits(scratch)?,
        address: url.to_owned(),
        rules,
    })
}

/// Why a registry's index cannot be fetched or read, or names no such
/// plugin. What a person reads is its `Display`.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RegistryError {
    #[error("index.json is not a plugin index: {error}")]
    NotIndex { error: serde_json::Error },
    #[error(
        "index.json is version {version}, and this lulu reads version {}",
        INDEX_VERSION
    )]
    Version { version: u32 },
    #[error("index.json lists {name:?}, which is not a plugin name")]
    NotName { name: String },
    #[error("index.json gives {name} the repository {url:?}, which is no git address")]
    Repository { name: String, url: String },
    #[error(
        "index.json gives {name} the subdir {dir:?}: it must be a folder inside \
         the repository, written without `..` or a leading `/`"
    )]
    Subdir { name: String, dir: String },
    #[error("the registry lists no plugin named {name}; `lulu plugin search` finds one")]
    Unlisted { name: String },
    /// The registry's repository could not be cloned.
    #[error(transparent)]
    Clone(#[from] SourceError),
    #[error("the registry at {url} has no readable index.json: {error}")]
    NoIndex { url: String, error: std::io::Error },
    #[error("index.json cannot be read: {error}")]
    Unreadable { error: std::io::Error },
    #[error("index.json is larger than {} MiB", MAX_INDEX_BYTES >> 20)]
    TooLarge,
    #[error("pins.json is not a list of release commits: {error}")]
    NotCommits { error: serde_json::Error },
    #[error(
        "pins.json is version {version}, and this lulu reads version {}",
        COMMITS_VERSION
    )]
    CommitsVersion { version: u32 },
    #[error(
        "pins.json gives {name} {version} the commit {commit:?}, which is not a full \
         40-character commit"
    )]
    NotCommit {
        name: String,
        version: String,
        commit: String,
    },
    #[error("pins.json cannot be read: {error}")]
    CommitsUnreadable { error: std::io::Error },
    #[error(
        "pins.json is larger than {} MiB",
        release_commits::MAX_COMMITS_BYTES >> 20
    )]
    CommitsTooLarge,
    #[error(
        "the registry lists {name} {version} and pins.json has no commit for it, so it was not \
         installed"
    )]
    Unpinned { name: String, version: String },
    /// `hint` is the argument that names the repository and the tag.
    #[error(
        "the registry lists no release {tag} of {name}; for a tag it does not list, name the \
         repository: {hint}"
    )]
    UnlistedVersion {
        name: String,
        tag: String,
        hint: String,
    },
    #[error(
        "index.json gives {name} the repository {url}, which is fetched over {transport}: a \
         registry's plugin comes over https or ssh"
    )]
    Transport {
        name: String,
        url: String,
        transport: &'static str,
    },
    #[error(
        "index.json gives {name} the local repository {url}, and the registry is not local: \
         nothing was fetched"
    )]
    LocalFromRemote { name: String, url: String },
}

#[cfg(test)]
mod tests;
