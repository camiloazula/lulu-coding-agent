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
//! The reading is strict: an unknown field, a `subdir` that leaves the
//! repository or an address that starts with `-` refuses the whole index, so
//! a typo never installs the wrong folder. A new field needs a new `version`.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::Path;

use serde::Deserialize;

use crate::manifest::valid_name;
use crate::semver::Version;
use crate::source::{clone_shallow, plain_subdir, Source};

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
    /// by a name that is not a plugin name; in words to show.
    pub fn parse(text: &str) -> Result<Self, String> {
        let raw: RawIndex = serde_json::from_str(text)
            .map_err(|error| format!("index.json is not a plugin index: {error}"))?;
        if raw.version != INDEX_VERSION {
            return Err(format!(
                "index.json is version {}, and this lulu reads version {INDEX_VERSION}",
                raw.version
            ));
        }
        if let Some(name) = raw.plugins.keys().find(|name| !valid_name(name)) {
            return Err(format!(
                "index.json lists {name:?}, which is not a plugin name"
            ));
        }
        for (name, entry) in &raw.plugins {
            if let Some(url) = &entry.repository {
                if url.trim().is_empty() || url.starts_with('-') {
                    return Err(format!(
                        "index.json gives {name} the repository {url:?}, which is no git address"
                    ));
                }
            }
            if let Some(dir) = &entry.subdir {
                if !plain_subdir(dir) {
                    return Err(format!(
                        "index.json gives {name} the subdir {dir:?}: it must be a folder inside \
                         the repository, written without `..` or a leading `/`"
                    ));
                }
            }
        }
        Ok(Self {
            plugins: raw.plugins,
        })
    }

    /// Where to fetch `name` from: the source `add` then installs. `tag` is
    /// the text after `@`, as written; `registry` is the registry's own
    /// address.
    ///
    /// # Errors
    ///
    /// The registry does not list `name`.
    pub fn source_of(
        &self,
        name: &str,
        tag: Option<&str>,
        registry: &str,
    ) -> Result<Source, String> {
        let entry = self.plugins.get(name).ok_or_else(|| {
            format!("the registry lists no plugin named {name}; `lulu plugin search` finds one")
        })?;
        let (url, subdir) = match (&entry.repository, &entry.subdir) {
            (Some(url), subdir) => (url.clone(), subdir.clone()),
            (None, subdir) => (
                registry.to_owned(),
                Some(subdir.clone().unwrap_or_else(|| name.to_owned())),
            ),
        };
        Ok(Source::Git {
            url,
            subdir,
            git_ref: tag.map(|tag| crate::source::release_ref(Some(name), tag)),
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

/// The registry as a person reads it: `owner/name` for a hosted git address
/// (`https://github.com/camiloazula/lulu-coding-agents-plugins.git`), else the
/// address as written.
#[must_use]
pub fn label(url: &str) -> String {
    let url = url.trim().trim_end_matches('/');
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
/// yet) and read its index.
///
/// # Errors
///
/// The clone failed, there is no `index.json` (or it is a link or too large),
/// or it is not an index; in words to show.
pub fn fetch(url: &str, scratch: &Path) -> Result<Index, String> {
    clone_shallow(url, None, scratch)?;
    let file = capabilities_core::workspace_fs::open_file_nofollow(
        scratch,
        Path::new("index.json"),
        "registry",
    )
    .map_err(|error| format!("the registry at {url} has no readable index.json: {error}"))?;
    let mut text = String::new();
    file.take(MAX_INDEX_BYTES + 1)
        .read_to_string(&mut text)
        .map_err(|error| format!("index.json cannot be read: {error}"))?;
    if text.len() as u64 > MAX_INDEX_BYTES {
        return Err(format!(
            "index.json is larger than {} MiB",
            MAX_INDEX_BYTES >> 20
        ));
    }
    Index::parse(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INDEX: &str = r#"{
        "version": 1,
        "plugins": {
            "alpha": {"description": "Gates the shell", "versions": ["0.1.0", "0.10.0", "0.9.0"],
                      "hooks": ["before_tool"], "language": "rust"},
            "beta": {"description": "Chrome", "repository": "https://x/y.git", "subdir": "b",
                     "hooks": ["after_tool"], "language": "typescript"},
            "gamma": {"repository": "https://x/z.git"}
        }
    }"#;

    #[test]
    fn an_index_is_read_and_searched() {
        let index = Index::parse(INDEX).unwrap();
        assert_eq!(index.plugins.len(), 3);
        assert_eq!(index.plugins["alpha"].latest(), Some("0.10.0"));
        assert_eq!(index.plugins["gamma"].latest(), None);
        let names = |words: &[&str]| -> Vec<&str> {
            let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
            index
                .search(&words)
                .into_iter()
                .map(|(name, _)| name)
                .collect()
        };
        assert_eq!(names(&["shell"]), ["alpha"]);
        assert_eq!(names(&["CHROME"]), ["beta"]);
        assert_eq!(names(&["typescript", "after_tool"]), ["beta"]);
        assert_eq!(names(&["shell", "chrome"]), Vec::<&str>::new());
        assert_eq!(names(&[]), ["alpha", "beta", "gamma"]);
        let line = search_line("alpha", &index.plugins["alpha"]);
        assert_eq!(
            line,
            "alpha  0.10.0  hooks: before_tool  language: rust  Gates the shell"
        );
    }

    #[test]
    fn a_registry_is_labelled_owner_slash_name() {
        for (url, label) in [
            (
                "https://github.com/camiloazula/lulu-coding-agents-plugins.git",
                "camiloazula/lulu-coding-agents-plugins",
            ),
            ("git@github.com:owner/repo.git", "owner/repo"),
            ("/tmp/registry", "/tmp/registry"),
            ("https://host/a/b/c.git", "https://host/a/b/c"),
        ] {
            assert_eq!(super::label(url), label, "{url}");
        }
    }

    #[test]
    fn a_name_resolves_to_a_repository_folder_and_tag() {
        let index = Index::parse(INDEX).unwrap();
        let registry = "https://reg/r.git";
        assert_eq!(
            index.source_of("alpha", None, registry),
            Ok(Source::Git {
                url: registry.into(),
                subdir: Some("alpha".into()),
                git_ref: None
            })
        );
        assert_eq!(
            index.source_of("beta", Some("1.2.3"), registry),
            Ok(Source::Git {
                url: "https://x/y.git".into(),
                subdir: Some("b".into()),
                git_ref: Some("beta/v1.2.3".into())
            })
        );
        // Another repository with no subdir: its root.
        assert_eq!(
            index.source_of("gamma", None, registry),
            Ok(Source::Git {
                url: "https://x/z.git".into(),
                subdir: None,
                git_ref: None
            })
        );
        assert!(index.source_of("nope", None, registry).is_err());
    }

    #[test]
    fn a_bad_index_is_refused_with_its_reason() {
        for bad in [
            "not json",
            r#"{"version": 2, "plugins": {}}"#,
            r#"{"plugins": {}}"#,
            r#"{"version": 1, "plugins": {"Bad Name": {}}}"#,
            // A field this lulu does not know: a misspelt `subdir` must not
            // quietly install the repository's root instead.
            r#"{"version": 1, "plugins": {"a": {"subdirr": "plugins/a"}}}"#,
            r#"{"version": 1, "plugins": {}, "mirror": "https://x/y.git"}"#,
            r#"{"version": 1, "plugins": {"a": {"subdir": "../up"}}}"#,
            r#"{"version": 1, "plugins": {"a": {"subdir": "/abs"}}}"#,
            r#"{"version": 1, "plugins": {"a": {"repository": "--upload-pack=x"}}}"#,
            r#"{"version": 1, "plugins": {"a": {"repository": " "}}}"#,
        ] {
            assert!(Index::parse(bad).is_err(), "{bad}");
        }
    }
}
