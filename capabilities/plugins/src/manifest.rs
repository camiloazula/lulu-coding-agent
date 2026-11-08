//! `plugin.json`, the Agent Plugins 1.0.0 manifest.
//!
//! The rules are the vendored `plugin.schema.json`'s
//! (`sdk/capabilities-core/golden/agent_plugins/1.0.0/`), written as typed
//! checks, and a test keeps the two equal. The one rule the schema states and
//! lulu relaxes is the spec's own: an unknown top-level field is reported and
//! ignored (§5.2), where the schema alone would refuse it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The one `$schema` lulu recognises for a manifest. It is compared as text and
/// never fetched.
pub const SCHEMA_ID: &str = "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json";
/// The one `$schema` lulu recognises for an `mcp.json`.
pub const MCP_SCHEMA_ID: &str = "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json";
/// The longest plugin name, in characters.
pub const MAX_NAME_LEN: usize = 64;
/// The fields the schema lists, which are the ones a manifest may hold.
pub const KNOWN_FIELDS: [&str; 10] = [
    "$schema",
    "name",
    "version",
    "description",
    "author",
    "homepage",
    "repository",
    "license",
    "keywords",
    "extensions",
];
/// The fields every manifest must hold.
pub const REQUIRED_FIELDS: [&str; 2] = ["$schema", "name"];
/// The fields of `author`, and the only ones it may hold.
pub const AUTHOR_FIELDS: [&str; 3] = ["name", "email", "url"];
/// lulu's extension namespace: where its hooks are declared.
pub const LULU_NAMESPACE: &str = "dev.lulu";
/// The most a `plugin.json` may hold. A manifest is a few lines.
pub const MAX_MANIFEST_BYTES: u64 = 256 * 1024;

/// Why a manifest rejects its plugin. Each names the violation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ManifestError {
    #[error("plugin.json is not valid JSON: {0}")]
    NotJson(String),
    #[error("plugin.json is not a JSON object")]
    NotObject,
    #[error("plugin.json has no $schema")]
    MissingSchema,
    #[error("plugin.json $schema is not the Agent Plugins 1.0.0 manifest schema (https://agent-plugins.org/schemas/1.0.0/plugin.schema.json)")]
    UnknownSchema,
    #[error("plugin.json has no name")]
    MissingName,
    #[error("plugin.json name is not a string")]
    NameNotString,
    #[error(
        "plugin.json name {0:?} breaks the name rule: 1 to 64 characters of a-z, 0-9, `-` and `.`, starting and ending with a letter or digit, with no `--` or `..`"
    )]
    BadName(String),
    #[error("plugin.json name {name:?} is not the folder name {folder:?}")]
    NameIsNotFolder { name: String, folder: String },
    #[error("plugin.json {field} must be {expected}")]
    BadField {
        field: &'static str,
        expected: &'static str,
    },
    #[error("plugin.json author has an unknown field {0:?}")]
    UnknownAuthorField(String),
}

/// `author`: three optional strings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Author {
    pub name: Option<String>,
    pub email: Option<String>,
    pub url: Option<String>,
}

/// A valid `plugin.json`.
#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub name: String,
    pub version: Option<String>,
    pub description: Option<String>,
    pub author: Option<Author>,
    pub homepage: Option<String>,
    pub repository: Option<String>,
    pub license: Option<String>,
    pub keywords: Vec<String>,
    /// Every namespace's data, by namespace. Empty when `extensions` was not
    /// an object of objects (it is then reported and ignored).
    pub extensions: BTreeMap<String, Value>,
    /// Top-level fields the schema does not list: reported and ignored.
    pub unknown_fields: Vec<String>,
    /// `extensions` was present and not an object of objects.
    pub extensions_ignored: bool,
    /// `extensions` was ignored and held lulu's own namespace `dev.lulu`:
    /// the hooks it may declare cannot be read, so they are refused whole and
    /// the plugin's gates deny.
    pub lulu_extension_ignored: bool,
    /// `${PLUGIN_ROOT}`: the plugin's folder.
    pub root: PathBuf,
    /// `${PLUGIN_DATA}`: the plugin's own storage, outside its folder.
    pub data_dir: PathBuf,
}

impl Manifest {
    /// Parse and validate `bytes` as the manifest of the plugin in `root`
    /// (whose folder name is the plugin's), with `data_dir` its storage.
    ///
    /// # Errors
    ///
    /// The first violation of the schema or of the name rule.
    pub fn parse(bytes: &[u8], root: &Path, data_dir: PathBuf) -> Result<Self, ManifestError> {
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|error| ManifestError::NotJson(error.to_string()))?;
        let Value::Object(map) = value else {
            return Err(ManifestError::NotObject);
        };

        match map.get("$schema") {
            None => return Err(ManifestError::MissingSchema),
            Some(Value::String(id)) if id == SCHEMA_ID => {}
            Some(_) => return Err(ManifestError::UnknownSchema),
        }
        let name = match map.get("name") {
            None => return Err(ManifestError::MissingName),
            Some(Value::String(name)) => name.clone(),
            Some(_) => return Err(ManifestError::NameNotString),
        };
        if !valid_name(&name) {
            return Err(ManifestError::BadName(name));
        }
        let folder = root
            .file_name()
            .map(|folder| folder.to_string_lossy().into_owned())
            .unwrap_or_default();
        if folder != name {
            return Err(ManifestError::NameIsNotFolder { name, folder });
        }

        let string = |field: &'static str| -> Result<Option<String>, ManifestError> {
            match map.get(field) {
                None => Ok(None),
                Some(Value::String(text)) => Ok(Some(text.clone())),
                Some(_) => Err(ManifestError::BadField {
                    field,
                    expected: "a string",
                }),
            }
        };
        let version = string("version")?;
        let description = string("description")?;
        let homepage = string("homepage")?;
        let repository = string("repository")?;
        let license = string("license")?;
        let keywords = keywords(map.get("keywords"))?;
        let author = author(map.get("author"))?;
        let (extensions, extensions_ignored) = extensions(map.get("extensions"));
        let lulu_extension_ignored = extensions_ignored
            && map
                .get("extensions")
                .and_then(Value::as_object)
                .is_some_and(|raw| raw.contains_key(LULU_NAMESPACE));
        let unknown_fields = map
            .keys()
            .filter(|key| !KNOWN_FIELDS.contains(&key.as_str()))
            .cloned()
            .collect();

        Ok(Self {
            name,
            version,
            description,
            author,
            homepage,
            repository,
            license,
            keywords,
            extensions,
            unknown_fields,
            extensions_ignored,
            lulu_extension_ignored,
            root: root.to_path_buf(),
            data_dir,
        })
    }

    /// `${PLUGIN_ROOT}`.
    #[must_use]
    pub fn plugin_root(&self) -> &Path {
        &self.root
    }

    /// `${PLUGIN_DATA}`.
    #[must_use]
    pub fn plugin_data(&self) -> &Path {
        &self.data_dir
    }

    /// The namespaces of `extensions` lulu does not implement, sorted.
    #[must_use]
    pub fn foreign_namespaces(&self) -> Vec<String> {
        self.extensions
            .keys()
            .filter(|namespace| namespace.as_str() != LULU_NAMESPACE)
            .cloned()
            .collect()
    }
}

fn keywords(value: Option<&Value>) -> Result<Vec<String>, ManifestError> {
    let bad = ManifestError::BadField {
        field: "keywords",
        expected: "an array of strings",
    };
    match value {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| item.as_str().map(str::to_owned).ok_or_else(|| bad.clone()))
            .collect(),
        Some(_) => Err(bad),
    }
}

fn author(value: Option<&Value>) -> Result<Option<Author>, ManifestError> {
    let bad = |expected| ManifestError::BadField {
        field: "author",
        expected,
    };
    let Some(value) = value else {
        return Ok(None);
    };
    let Value::Object(map) = value else {
        return Err(bad("an object"));
    };
    if let Some(unknown) = map
        .keys()
        .find(|key| !AUTHOR_FIELDS.contains(&key.as_str()))
    {
        return Err(ManifestError::UnknownAuthorField(unknown.clone()));
    }
    let field = |key: &str| -> Result<Option<String>, ManifestError> {
        match map.get(key) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text.clone())),
            Some(_) => Err(bad("an object of strings")),
        }
    };
    Ok(Some(Author {
        name: field("name")?,
        email: field("email")?,
        url: field("url")?,
    }))
}

/// `extensions` as the spec (§8.1) wants it, an object of objects. Anything
/// else is reported and ignored whole, not refused.
fn extensions(value: Option<&Value>) -> (BTreeMap<String, Value>, bool) {
    match value {
        None => (BTreeMap::new(), false),
        Some(Value::Object(map)) if map.values().all(Value::is_object) => (
            map.iter()
                .map(|(namespace, data)| (namespace.clone(), data.clone()))
                .collect(),
            false,
        ),
        Some(_) => (BTreeMap::new(), true),
    }
}

/// The schema's name pattern, `^(?!.*(?:--|\.\.))[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?$`
/// with `minLength` 1 and `maxLength` 64, written without the look-ahead the
/// `regex` crate has not got.
#[must_use]
pub fn valid_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    let alnum = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    if bytes.is_empty() || bytes.len() > MAX_NAME_LEN {
        return false;
    }
    if !alnum(bytes[0]) || !alnum(bytes[bytes.len() - 1]) {
        return false;
    }
    if !bytes
        .iter()
        .all(|&byte| alnum(byte) || byte == b'-' || byte == b'.')
    {
        return false;
    }
    !(name.contains("--") || name.contains(".."))
}

/// Whether `name` looks like a reverse-domain namespace (`com.example.other`):
/// two or more dot-separated labels of lowercase letters, digits and hyphens.
#[must_use]
pub fn is_namespace_like(name: &str) -> bool {
    let mut labels = 0;
    for label in name.split('.') {
        let ok = !label.is_empty()
            && label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        if !ok {
            return false;
        }
        labels += 1;
    }
    labels >= 2
}
