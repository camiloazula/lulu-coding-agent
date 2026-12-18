//! Where a server's secret comes from when the OS keyring is off by choice
//! (`key_store: env`, or `LULU_KEYRING=memory`).
//!
//! Under the keyring a server's secret is read from the credential store
//! (`mcp:<server>:<variable>`), where the person typed it for that one server.
//! Where the keyring is off there is no store to read, so each declared secret
//! `VAR` is read from lulu's own environment instead, by one of two rules:
//!
//! - A server the user configured themselves (`mcp.servers` in their own
//!   config) reads the variable of the same name, or the one they mapped it to:
//!   they wrote the server, so naming the secret was their act.
//! - A plugin's server reads **nothing** until the user allows it, with an
//!   entry for it in their own `secret_env`. A plugin names its secrets, and
//!   lulu's environment holds `ANTHROPIC_API_KEY`, `GITHUB_TOKEN` and the
//!   like: reading the variable a plugin names would hand its server any of
//!   them. The entry is the consent, one variable of one server at a time; the
//!   plain identity mapping `BRAVE_API_KEY: BRAVE_API_KEY` is the usual one, and
//!   what a `Use $BRAVE_API_KEY` action in a frontend writes ([`SecretEnv::allow`]).
//!
//! ```yaml
//! capabilities:
//!   mcp:
//!     configurations:
//!       secret_env:
//!         lulu-brave/lulu-brave:      # the server's id, as `/status` names it
//!           BRAVE_API_KEY: WORK_BRAVE_KEY
//! ```
//!
//! The map is keyed by the server's id, then by the variable the server
//! declares, so it covers a plugin's server (which has no entry of its own in
//! the config) and one the user configured alike, and the mapping of one
//! server never reaches another's. It is read from the user's own config
//! only: a project's is dropped by the merge, and named in its notice
//! (`GLOBAL_ONLY`), because it chooses which variable of the user's
//! environment a server is handed.
//!
//! The rules are here once, so the MCP capability that reads the variable and
//! every frontend that says where a key comes from agree
//! ([`SecretEnv::source`], [`from_env_words`], [`export_words`]).

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::sanitize_text;
use crate::SecretFromStore;

/// The capability whose configuration holds the map.
const MCP_CAPABILITY: &str = "mcp";

/// The setting of the `mcp` capability that holds the map: server id, then
/// the variable the server declares, then the variable of lulu's environment
/// it is read from.
pub const CONFIG_SECRET_ENV: &str = "secret_env";

/// How many characters of a mapped name a sentence shows: the name is from a
/// file.
const SHOWN_NAME: usize = 40;

/// Whether the server `id` is a plugin's (`<plugin>/<server>`) and not one the
/// user configured: a name the user gives a server holds no `/` (a name that
/// does is refused), so the id says whose it is wherever only the id is at hand.
#[must_use]
pub fn is_plugin_server(id: &str) -> bool {
    id.contains('/')
}

/// Where one declared secret is read from, where the keyring is off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvSource {
    /// From this variable of lulu's environment.
    Variable(String),
    /// A plugin's secret the user has not allowed: nothing is read. The
    /// variable it would be read from once they do (its own name).
    NotAllowed(String),
    /// The user's mapping cannot be used, in words for the row that shows it.
    Unusable(String),
}

impl EnvSource {
    /// The variable that is read, when one is.
    #[must_use]
    pub fn variable(&self) -> Option<&str> {
        match self {
            Self::Variable(variable) => Some(variable),
            Self::NotAllowed(_) | Self::Unusable(_) => None,
        }
    }

    /// The variable a plugin's secret is read from once the user allows it,
    /// when it awaits that.
    #[must_use]
    pub fn awaiting(&self) -> Option<&str> {
        match self {
            Self::NotAllowed(variable) => Some(variable),
            Self::Variable(_) | Self::Unusable(_) => None,
        }
    }
}

/// What the config holds under one server's id.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Entry {
    /// Declared variable to the variable it is read from, as written (judged
    /// when asked for, so a bad name is said where it is used).
    Names(BTreeMap<String, String>),
    /// Something that is not a mapping of names: every secret of the server
    /// reads as one that cannot be used, never as the default.
    Malformed,
}

/// The part of the user's `secret_env` that is one server's, and whose server
/// it is: what decides where each of its secrets is read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerEnv {
    server: String,
    entry: Option<Entry>,
}

impl ServerEnv {
    /// A server with no mapping of its own: the user's reads its secrets from
    /// the variables of their names, a plugin's from none.
    #[must_use]
    pub fn unmapped(server: &str) -> Self {
        Self {
            server: server.to_owned(),
            entry: None,
        }
    }

    /// Where the secret `declared` of this server is read from.
    #[must_use]
    pub fn source(&self, declared: &str) -> EnvSource {
        let mapped = match &self.entry {
            None => None,
            Some(Entry::Names(names)) => names.get(declared),
            Some(Entry::Malformed) => {
                let shown: String = sanitize_text(&self.server)
                    .chars()
                    .take(SHOWN_NAME)
                    .collect();
                return EnvSource::Unusable(format!(
                    "secret_env for {shown:?} is not a mapping of variable names, so {declared} \
                     cannot be read"
                ));
            }
        };
        match mapped {
            None if is_plugin_server(&self.server) => EnvSource::NotAllowed(declared.to_owned()),
            None => EnvSource::Variable(declared.to_owned()),
            Some(name) => match mapped_problem(name) {
                None => EnvSource::Variable(name.clone()),
                Some(why) => {
                    let shown: String = sanitize_text(name).chars().take(SHOWN_NAME).collect();
                    EnvSource::Unusable(format!(
                        "secret_env maps {declared} to {shown:?}, which cannot be used: {why}"
                    ))
                }
            },
        }
    }

    /// [`Self::source`] for a declared secret.
    #[must_use]
    pub fn source_of(&self, secret: &SecretFromStore) -> EnvSource {
        self.source(&secret.env)
    }

    /// Whether the user mapped the secret `declared` (to a name that may not be
    /// usable): what a plugin's secret needs before anything is read.
    #[must_use]
    pub fn maps(&self, declared: &str) -> bool {
        matches!(&self.entry, Some(Entry::Names(names)) if names.contains_key(declared))
    }
}

/// The variables of lulu's own environment each server's secrets are read
/// from, as the user's config maps them: what is not mapped is read from the
/// variable of the same name for a server the user configured, and not at all
/// for a plugin's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SecretEnv {
    /// By server id.
    mapped: BTreeMap<String, Entry>,
}

impl SecretEnv {
    /// The map `cfg` holds: its `mcp` capability's `secret_env`. A project
    /// config never has one (the merge drops it); an entry that is not a
    /// mapping of names is kept as one that cannot be used, so its secrets
    /// read as not set and say why, never as the default.
    #[must_use]
    pub fn of_config(cfg: &config::Config) -> Self {
        cfg.capability_config_value(MCP_CAPABILITY, CONFIG_SECRET_ENV)
            .map(Self::from_value)
            .unwrap_or_default()
    }

    /// The map `value` (the setting's value) holds.
    #[must_use]
    pub fn from_value(value: &Value) -> Self {
        let mut mapped = BTreeMap::new();
        for (server, variables) in value.as_object().into_iter().flatten() {
            let entry = match variables.as_object() {
                Some(variables) => Entry::Names(
                    variables
                        .iter()
                        .map(|(declared, source)| {
                            (
                                declared.clone(),
                                source.as_str().unwrap_or_default().to_owned(),
                            )
                        })
                        .collect(),
                ),
                None => Entry::Malformed,
            };
            mapped.insert(server.clone(), entry);
        }
        Self { mapped }
    }

    /// The part of the map that is the server `server`'s.
    #[must_use]
    pub fn for_server(&self, server: &str) -> ServerEnv {
        ServerEnv {
            server: server.to_owned(),
            entry: self.mapped.get(server).cloned(),
        }
    }

    /// Where the secret `declared` of the server `server` is read from.
    #[must_use]
    pub fn source(&self, server: &str, declared: &str) -> EnvSource {
        self.for_server(server).source(declared)
    }

    /// [`Self::source`] for a declared secret.
    #[must_use]
    pub fn source_of(&self, server: &str, secret: &SecretFromStore) -> EnvSource {
        self.source(server, &secret.env)
    }

    /// Allow the server `server` to read its secret `declared` from the
    /// variable of the same name: the entry a plugin's secret needs before
    /// anything is read, written to the user's own config `cfg`. What else the
    /// map holds is kept; an entry of the server that is not a mapping is
    /// replaced by one.
    pub fn allow(cfg: &mut config::Config, server: &str, declared: &str) {
        let mut all = Self::object_of(cfg);
        let entry = all
            .entry(server.to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        if !entry.is_object() {
            *entry = Value::Object(Map::new());
        }
        if let Some(names) = entry.as_object_mut() {
            names.insert(declared.to_owned(), Value::String(declared.to_owned()));
        }
        cfg.set_capability_config_value(MCP_CAPABILITY, CONFIG_SECRET_ENV, Value::Object(all));
    }

    /// Take the user's mapping of the secret `declared` of the server `server`
    /// away from `cfg`: a plugin's secret is read no more. An entry left empty
    /// goes, and so does a map left empty.
    pub fn revoke(cfg: &mut config::Config, server: &str, declared: &str) {
        let mut all = Self::object_of(cfg);
        if let Some(Value::Object(names)) = all.get_mut(server) {
            names.remove(declared);
            if names.is_empty() {
                all.remove(server);
            }
        }
        if all.is_empty() {
            cfg.remove_capability_config(MCP_CAPABILITY, CONFIG_SECRET_ENV);
        } else {
            cfg.set_capability_config_value(MCP_CAPABILITY, CONFIG_SECRET_ENV, Value::Object(all));
        }
    }

    fn object_of(cfg: &config::Config) -> Map<String, Value> {
        cfg.capability_config_value(MCP_CAPABILITY, CONFIG_SECRET_ENV)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    }
}

/// Why `name` cannot be the variable a secret is read from, by the rules a
/// declared secret's variable keeps ([`SecretFromStore::check`]) except its
/// capital letters: it is a name in the person's own environment.
fn mapped_problem(name: &str) -> Option<String> {
    if !config::schema::is_variable_name(name) {
        return Some(
            "it must be a variable name of letters, digits and _, not starting with a digit"
                .to_owned(),
        );
    }
    crate::secret_from_store::reserved_problem(name)
}

/// How a secret read from the environment stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnvStanding {
    /// Its variable is set.
    Set,
    /// Its variable is not set, and the server runs without it.
    MissingOptional,
    /// Its variable is not set, and the server needs it.
    Missing,
}

/// What a key row says of a secret read from the environment, where the label
/// is named beside it: `From $BRAVE_API_KEY · set`, or what to do about it.
#[must_use]
pub fn from_env_words(variable: &str, standing: EnvStanding) -> String {
    match standing {
        EnvStanding::Set => format!("From ${variable} · set"),
        EnvStanding::MissingOptional => format!("From ${variable} · not set (optional)"),
        EnvStanding::Missing => {
            format!("From ${variable} · not set — export it before starting lulu")
        }
    }
}

/// What a key row says of a plugin's secret the user has not allowed: nothing
/// is read until they choose the action named `Use $VAR`.
#[must_use]
pub fn not_allowed_words(variable: &str) -> String {
    format!("Not read until you allow it: {}", use_words(variable))
}

/// The name of the action that allows a plugin's secret to be read from its
/// variable: `Use $BRAVE_API_KEY`.
#[must_use]
pub fn use_words(variable: &str) -> String {
    format!("Use ${variable}")
}

/// What to do about secrets that are not set, as a refusal says it: `export
/// BRAVE_API_KEY before you start lulu`.
#[must_use]
pub fn export_words(variables: &[String]) -> String {
    format!(
        "export {} before you start lulu (it is read once, when the server starts)",
        joined(variables)
    )
}

/// What to do about a plugin's secrets that are not read until the user allows
/// them, as a refusal says it, in every frontend's terms: where each one's
/// action is.
#[must_use]
pub fn allow_words(variables: &[String]) -> String {
    format!(
        "{} {} not read until you allow {}: choose {} on the key (Settings › Plugins, \
         `/plugins` in the terminal, the key's option in an editor), or map {} under \
         secret_env in your own config",
        joined(variables),
        if variables.len() == 1 { "is" } else { "are" },
        if variables.len() == 1 { "it" } else { "them" },
        variables
            .iter()
            .map(|variable| use_words(variable))
            .collect::<Vec<_>>()
            .join(" or "),
        if variables.len() == 1 { "it" } else { "each" },
    )
}

fn joined(variables: &[String]) -> String {
    match variables {
        [] => String::new(),
        [only] => only.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

#[cfg(test)]
mod tests;
