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

use crate::plain_text::sanitize_text;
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

/// What a key row says of a secret read from the environment, where the label
/// is named beside it: `From $BRAVE_API_KEY · set`, or what to do about it.
#[must_use]
pub fn from_env_words(variable: &str, set: bool, optional: bool) -> String {
    if set {
        format!("From ${variable} · set")
    } else if optional {
        format!("From ${variable} · not set (optional)")
    } else {
        format!("From ${variable} · not set — export it before starting lulu")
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
#[allow(
    clippy::unwrap_used,
    reason = "tests: a failed step should fail the test loudly"
)]
mod tests {
    use serde_json::json;

    use super::*;

    fn map(value: &Value) -> SecretEnv {
        SecretEnv::from_value(value)
    }

    fn variable(env: &SecretEnv, server: &str, declared: &str) -> Result<String, String> {
        match env.source(server, declared) {
            EnvSource::Variable(variable) => Ok(variable),
            EnvSource::NotAllowed(variable) => Err(format!("not allowed: {variable}")),
            EnvSource::Unusable(why) => Err(why),
        }
    }

    /// A server the user configured reads the variable of its secret's own
    /// name unless the map renames it; the part of the map of another server
    /// or another variable changes nothing.
    #[test]
    fn a_users_server_reads_the_variable_of_its_own_name_unless_mapped() {
        let env = map(&json!({"mine": {"BRAVE_API_KEY": "WORK_BRAVE"}}));
        assert_eq!(
            variable(&env, "mine", "BRAVE_API_KEY").unwrap(),
            "WORK_BRAVE"
        );
        assert_eq!(variable(&env, "mine", "OTHER").unwrap(), "OTHER");
        assert_eq!(
            variable(&env, "yours", "BRAVE_API_KEY").unwrap(),
            "BRAVE_API_KEY"
        );
        assert_eq!(
            variable(&SecretEnv::default(), "mine", "BRAVE_API_KEY").unwrap(),
            "BRAVE_API_KEY"
        );
    }

    /// A plugin's server (`<plugin>/<server>`) reads nothing by default, not
    /// even the variable of its secret's own name: the entry is the consent.
    #[test]
    fn a_plugins_server_reads_only_what_the_user_mapped() {
        let env = map(&json!({"p/s": {"BRAVE_API_KEY": "WORK_BRAVE", "SAME": "SAME"}}));
        assert_eq!(
            variable(&env, "p/s", "BRAVE_API_KEY").unwrap(),
            "WORK_BRAVE"
        );
        assert_eq!(variable(&env, "p/s", "SAME").unwrap(), "SAME");
        // Not mapped: awaits the user, naming the variable the action reads.
        assert_eq!(
            env.source("p/s", "ANTHROPIC_API_KEY"),
            EnvSource::NotAllowed("ANTHROPIC_API_KEY".to_owned())
        );
        // The mapping of another plugin's server is not this one's.
        assert_eq!(
            env.source("q/s", "SAME"),
            EnvSource::NotAllowed("SAME".to_owned())
        );
        assert_eq!(
            SecretEnv::default().source("p/s", "AWS_SECRET_ACCESS_KEY"),
            EnvSource::NotAllowed("AWS_SECRET_ACCESS_KEY".to_owned())
        );
        assert!(env.for_server("p/s").maps("SAME"));
        assert!(!env.for_server("p/s").maps("OTHER"));
        assert!(!env.for_server("q/s").maps("SAME"));
        assert!(is_plugin_server("p/s") && !is_plugin_server("mine"));
    }

    #[test]
    fn a_mapping_that_cannot_be_used_reads_nothing_and_says_why() {
        for (bad, says) in [
            (json!("PATH"), "needs to run"),
            (json!("HOME"), "needs to run"),
            (json!("PLUGIN_ROOT"), "lulu sets it"),
            (json!("2KEY"), "variable name"),
            (json!("A-B"), "variable name"),
            (json!(""), "variable name"),
            (json!(7), "variable name"),
            (json!(true), "variable name"),
            (json!("x\u{1b}[31m"), "variable name"),
        ] {
            for server in ["p/s", "mine"] {
                let env = map(&json!({server: {"KEY": bad.clone()}}));
                let why = variable(&env, server, "KEY").unwrap_err();
                assert!(why.starts_with("secret_env maps KEY to"), "{bad}: {why}");
                assert!(why.contains(says), "{bad}: {why}");
                assert!(!why.contains('\u{1b}'), "{why:?}");
            }
        }
        // A name from a file is cut before it is shown.
        let long = "A".repeat(500) + "-";
        let why = variable(&map(&json!({"p/s": {"KEY": long}})), "p/s", "KEY").unwrap_err();
        assert!(why.len() < 200, "{why}");
        // A lower-case name in the person's own environment is fine.
        assert_eq!(
            variable(&map(&json!({"p/s": {"KEY": "work_key"}})), "p/s", "KEY").unwrap(),
            "work_key"
        );
    }

    /// An entry of a server that is not a mapping of names does not fall back
    /// to the default for any of its secrets, a user's server included.
    #[test]
    fn an_entry_that_is_not_a_mapping_makes_each_secret_of_the_server_unusable() {
        for server in ["p/s", "mine"] {
            for entry in [json!("X"), json!(["A"]), json!(7), json!(null)] {
                let env = map(&json!({server: entry.clone()}));
                for declared in ["A", "B"] {
                    let why = variable(&env, server, declared).unwrap_err();
                    assert!(
                        why.contains("is not a mapping of variable names")
                            && why.contains(declared),
                        "{server} {entry}: {why}"
                    );
                }
                // Another server is not affected.
                assert!(variable(&env, "other", "A").is_ok() || is_plugin_server("other"));
            }
        }
        for value in [json!(null), json!("x"), json!([1])] {
            assert_eq!(map(&value), SecretEnv::default(), "{value}");
        }
    }

    #[test]
    fn allowing_writes_the_identity_mapping_and_keeps_the_rest() {
        let mut cfg = config::Config::default();
        SecretEnv::allow(&mut cfg, "p/s", "KEY_A");
        SecretEnv::allow(&mut cfg, "p/s", "KEY_B");
        SecretEnv::allow(&mut cfg, "q/s", "KEY_A");
        assert_eq!(
            cfg.capability_config_value("mcp", "secret_env"),
            Some(&json!({"p/s": {"KEY_A": "KEY_A", "KEY_B": "KEY_B"}, "q/s": {"KEY_A": "KEY_A"}}))
        );
        let env = SecretEnv::of_config(&cfg);
        assert_eq!(variable(&env, "p/s", "KEY_A").unwrap(), "KEY_A");
        assert_eq!(variable(&env, "q/s", "KEY_A").unwrap(), "KEY_A");
        assert!(variable(&env, "q/s", "KEY_B").is_err());

        // Revoking takes one variable away, then the entry, then the map.
        SecretEnv::revoke(&mut cfg, "p/s", "KEY_A");
        assert_eq!(
            cfg.capability_config_value("mcp", "secret_env"),
            Some(&json!({"p/s": {"KEY_B": "KEY_B"}, "q/s": {"KEY_A": "KEY_A"}}))
        );
        SecretEnv::revoke(&mut cfg, "p/s", "KEY_B");
        SecretEnv::revoke(&mut cfg, "q/s", "KEY_A");
        assert_eq!(cfg.capability_config_value("mcp", "secret_env"), None);
        // Revoking what is not there changes nothing.
        SecretEnv::revoke(&mut cfg, "q/s", "KEY_A");
        assert_eq!(cfg.capability_config_value("mcp", "secret_env"), None);

        // An entry that is not a mapping is replaced by one that is.
        let mut broken = config::Config::default();
        broken.set_capability_config_value("mcp", "secret_env", json!({"p/s": "oops"}));
        SecretEnv::allow(&mut broken, "p/s", "KEY_A");
        assert_eq!(
            broken.capability_config_value("mcp", "secret_env"),
            Some(&json!({"p/s": {"KEY_A": "KEY_A"}}))
        );
    }

    /// Every variable a server can be made to read (a mapping that can be used)
    /// is one the shell and the hooks of other plugins are kept from
    /// (`Config::secret_env_vars`): the two read the same map, and the one
    /// that scrubs takes at least what the one that reads takes.
    #[test]
    fn what_can_be_read_is_scrubbed_from_commands() {
        let map_json = json!({
            "p/s": {"A": "ONE", "B": "two_lower", "C": "PATH", "D": "9X", "E": "PLUGIN_ROOT"},
            "mine": {"A": "THREE", "F": ""},
            "bad": "oops",
        });
        let mut cfg = config::Config::default();
        cfg.set_capability_config_value("mcp", "secret_env", map_json.clone());
        cfg.set_keys_in_force(config::KeysInForce::Env { by_variable: false });
        let scrubbed = cfg.secret_env_vars();
        let env = map(&map_json);
        for server in ["p/s", "mine", "bad"] {
            for declared in ["A", "B", "C", "D", "E", "F", "G"] {
                if let EnvSource::Variable(read) = env.source(server, declared) {
                    if env.for_server(server).maps(declared) {
                        assert!(
                            scrubbed.contains(&read),
                            "{server} {declared} reads {read}, which is not scrubbed: {scrubbed:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_words_say_where_the_key_comes_from_and_what_to_do() {
        assert_eq!(
            from_env_words("BRAVE_API_KEY", true, false),
            "From $BRAVE_API_KEY · set"
        );
        assert_eq!(
            from_env_words("BRAVE_API_KEY", false, false),
            "From $BRAVE_API_KEY · not set — export it before starting lulu"
        );
        assert_eq!(
            from_env_words("BRAVE_API_KEY", false, true),
            "From $BRAVE_API_KEY · not set (optional)"
        );
        assert_eq!(
            not_allowed_words("BRAVE_API_KEY"),
            "Not read until you allow it: Use $BRAVE_API_KEY"
        );
        assert_eq!(
            export_words(&["A".to_owned()]),
            "export A before you start lulu (it is read once, when the server starts)"
        );
        assert!(
            export_words(&["A".to_owned(), "B".to_owned(), "C".to_owned()])
                .starts_with("export A, B and C before")
        );
        let allow = allow_words(&["A".to_owned()]);
        assert!(
            allow.starts_with("A is not read until you allow it: choose Use $A"),
            "{allow}"
        );
        assert!(allow_words(&["A".to_owned(), "B".to_owned()]).starts_with("A and B are not read"));
    }
}
