//! A secret an MCP server is owed from lulu's credential store: the variable it
//! is set in when the server starts, and the words a person reads about it.
//!
//! A plugin declares one in the `secrets` stanza of its `dev.lulu/hooks.json`
//! ([`SecretDeclaration`]), and a server the user configured in the `secrets`
//! list under `capabilities.mcp.configurations.servers.<name>` (a list of
//! [`SecretFromStore`]). Neither holds the value: it lives in the OS keyring,
//! under the account `mcp:<server>:<variable>`
//! ([`config::credentials::mcp_server_account`]), and the MCP capability reads
//! it as the server spawns and sets it in that one child's environment.
//!
//! The rules are here once, so a plugin's stanza and a user's config are
//! judged alike ([`SecretFromStore::check`]), and every frontend says a key's
//! state in the same words ([`SecretFromStore::note`]).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The longest `label`, in characters.
pub const MAX_SECRET_LABEL: usize = 60;

/// One secret a server is owed: what `secrets` lists for a server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretFromStore {
    /// The environment variable the server reads the secret from, such as
    /// `TAVILY_API_KEY`: capital letters, digits and `_`, not starting with a
    /// digit, never `PLUGIN_ROOT` or `PLUGIN_DATA` and never a variable a
    /// process needs to run (`PATH`, `HOME`).
    pub env: String,
    /// What a person reads about it, such as `Tavily API key`: one line of
    /// 60 characters at most.
    pub label: String,
    /// Where the person gets the secret, such as `https://app.tavily.com`:
    /// an `https` address, shown as a hint beside the key's field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The server works without it (with less): when no value is kept the
    /// server starts with the variable unset, its row says `no key
    /// (optional)`, and its tools are called as usual. Without this a missing
    /// key refuses every tool call of the server before it reaches it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
}

/// One entry of the `secrets` stanza of a plugin's `dev.lulu/hooks.json`: a
/// secret one of the plugin's MCP servers is owed from lulu's credential
/// store, set in that server's environment as it starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretDeclaration {
    /// The name of a `stdio` server in the plugin's `mcp.json`.
    pub server: String,
    /// The environment variable the server reads the secret from, such as
    /// `TAVILY_API_KEY`: capital letters, digits and `_`, not starting with a
    /// digit; never `PLUGIN_ROOT` or `PLUGIN_DATA`, never a variable a process
    /// needs to run (`PATH`, `HOME`), and never one `mcp.json` already sets for
    /// that server in its `env`.
    pub env: String,
    /// What a person reads about it, such as `Tavily API key`: one line of 60
    /// characters at most.
    pub label: String,
    /// Where the person gets the secret, such as `https://app.tavily.com`: an
    /// `https` address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// `true` when the server works without it: with no value kept the server
    /// starts with the variable unset and its tools are called as usual. By
    /// default a missing key refuses every tool call of the server.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
}

/// The secrets one MCP server is owed, with the server they are for: what a
/// frontend lists as key rows ([`SecretFromStore::account`] names where each
/// is kept).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSecrets {
    /// The server's id among the configured servers: `<plugin>/<server>` for
    /// a plugin's, the user's own name for one they configured.
    pub server: String,
    /// The plugin that declares the server, when one does.
    pub plugin: Option<String>,
    /// The secrets that can be used (each passed [`SecretFromStore::check`]),
    /// in the order they are declared.
    pub secrets: Vec<SecretFromStore>,
}

impl ServerSecrets {
    /// The secrets of the server `server` of `plugin`; `None` when it has
    /// none that can be used.
    #[must_use]
    pub fn of_plugin(
        plugin: &str,
        server: &str,
        secrets: impl IntoIterator<Item = SecretFromStore>,
    ) -> Option<Self> {
        Self::collect(
            format!("{plugin}/{server}"),
            Some(plugin.to_owned()),
            secrets,
        )
    }

    /// The secrets of a server the user configured, read from the `secrets`
    /// list of its configuration; `None` when it has none that can be used.
    #[must_use]
    pub fn of_config(server: &str, configuration: &serde_json::Value) -> Option<Self> {
        let list = configuration.get("secrets")?.as_array()?;
        Self::collect(
            server.to_owned(),
            None,
            list.iter()
                .filter_map(|entry| serde_json::from_value::<SecretFromStore>(entry.clone()).ok()),
        )
    }

    /// What the server asks for, said once whatever the frontend: `server:
    /// BRAVE_API_KEY (Brave API key), GITHUB_TOKEN (Token, optional)`. Where a
    /// plugin is installed or trusted, the person sees which variables it will
    /// name before anything reads one. Never a value.
    #[must_use]
    pub fn asks_for(&self) -> String {
        let secrets: Vec<String> = self
            .secrets
            .iter()
            .map(|secret| {
                format!(
                    "{} ({}{})",
                    secret.env,
                    secret.label,
                    if secret.optional { ", optional" } else { "" }
                )
            })
            .collect();
        format!("{}: {}", self.server, secrets.join(", "))
    }

    fn collect(
        server: String,
        plugin: Option<String>,
        secrets: impl IntoIterator<Item = SecretFromStore>,
    ) -> Option<Self> {
        let secrets: Vec<SecretFromStore> = secrets
            .into_iter()
            .filter(|secret| secret.check().is_ok())
            .collect();
        (!secrets.is_empty()).then_some(Self {
            server,
            plugin,
            secrets,
        })
    }
}

impl SecretDeclaration {
    /// The secret, without the server it is for.
    #[must_use]
    pub fn secret(&self) -> SecretFromStore {
        SecretFromStore {
            env: self.env.clone(),
            label: self.label.clone(),
            url: self.url.clone(),
            optional: self.optional,
        }
    }
}

/// Why `name` may not be the variable of a secret, whoever names it (a
/// declaration, or the user's own mapping): lulu sets it, or a process needs it
/// to run. `None` for any other name.
pub(crate) fn reserved_problem(name: &str) -> Option<String> {
    if name == "PLUGIN_ROOT" || name == "PLUGIN_DATA" {
        return Some("lulu sets it, and a secret may not".to_owned());
    }
    (!config::is_key_variable_name(name))
        .then(|| "a variable a process needs to run, never a secret".to_owned())
}

impl SecretFromStore {
    /// Whether the declaration can be used: the variable, the label and the
    /// address by the rules on the fields.
    ///
    /// # Errors
    ///
    /// Why it cannot, in words for the row that shows it.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn check(&self) -> Result<(), String> {
        let env = self.env.as_str();
        let shaped = env
            .chars()
            .next()
            .is_some_and(|first| first.is_ascii_uppercase() || first == '_')
            && env
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        if !shaped {
            return Err(
                "env must be a variable name of capital letters, digits and _ (TAVILY_API_KEY)"
                    .to_owned(),
            );
        }
        if let Some(why) = reserved_problem(env) {
            return Err(format!("env names {env}: {why}"));
        }
        let label = self.label.trim();
        if label.is_empty() {
            return Err("label is empty".to_owned());
        }
        if self.label.chars().count() > MAX_SECRET_LABEL {
            return Err(format!(
                "label is longer than {MAX_SECRET_LABEL} characters"
            ));
        }
        if self.label.chars().any(char::is_control) {
            return Err("label must be one line".to_owned());
        }
        if let Some(address) = &self.url {
            let parsed = url::Url::parse(address)
                .map_err(|error| format!("url is not an address: {error}"))?;
            if parsed.scheme() != "https" {
                return Err("url must be an https address".to_owned());
            }
            if !parsed.username().is_empty() || parsed.password().is_some() {
                return Err("url holds a user name or password".to_owned());
            }
            if parsed.host().is_none() {
                return Err("url has no host".to_owned());
            }
        }
        Ok(())
    }

    /// The account the value is kept under for the server `server` (its id
    /// among the configured servers: `<plugin>/<server>` for a plugin's).
    #[must_use]
    pub fn account(&self, server: &str) -> String {
        config::credentials::mcp_server_account(server, &self.env)
    }

    /// Where to get the secret, as the hint beside its field: `Get a key at
    /// app.tavily.com` for the address `https://app.tavily.com/home`. `None`
    /// when no address is declared, or it has no host.
    #[must_use]
    pub fn hint(&self) -> Option<String> {
        let parsed = url::Url::parse(self.url.as_deref()?).ok()?;
        let host = parsed.host_str()?;
        Some(format!("Get a key at {host}"))
    }

    /// What a row says of this secret: `key set: <label>` when a value is
    /// kept, else `key missing: <label>`, or `no key (optional): <label>`
    /// for one the server works without. Never the value.
    #[must_use]
    pub fn note(&self, set: bool) -> String {
        let label = &self.label;
        if set {
            format!("key set: {label}")
        } else if self.optional {
            format!("no key (optional): {label}")
        } else {
            format!("key missing: {label}")
        }
    }
}

impl SecretFromStore {
    /// [`Self::note`] where the secret is read from lulu's environment (the OS
    /// keyring is off by choice): which variable it comes from, and what to do
    /// when it is not set. `source` says where the user's config has it read
    /// from ([`crate::SecretEnv`]). Never the value.
    #[must_use]
    pub fn env_note(&self, source: &crate::EnvSource, set: bool) -> String {
        let label = &self.label;
        let state = if set && source.variable().is_some() {
            "key set"
        } else if self.optional {
            "no key (optional)"
        } else {
            "key missing"
        };
        match source {
            crate::EnvSource::Variable(variable) if set || self.optional => {
                format!("{state}: {label} (from ${variable})")
            }
            crate::EnvSource::Variable(variable) => {
                format!("{state}: {label} (export ${variable} before starting lulu)")
            }
            crate::EnvSource::NotAllowed(variable) => {
                format!("{state}: {label} (not read until you allow it: use ${variable})")
            }
            crate::EnvSource::Unusable(why) => format!("{state}: {label} ({why})"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{SecretDeclaration, SecretFromStore};
    use crate::EnvSource;
    use tool_types::{check_golden, render_golden};

    fn secret(env: &str, label: &str, url: Option<&str>) -> SecretFromStore {
        SecretFromStore {
            env: env.to_owned(),
            label: label.to_owned(),
            url: url.map(str::to_owned),
            optional: false,
        }
    }

    #[test]
    fn a_good_declaration_passes() {
        assert_eq!(
            secret(
                "TAVILY_API_KEY",
                "Tavily API key",
                Some("https://app.tavily.com")
            )
            .check(),
            Ok(())
        );
        assert_eq!(secret("_TOKEN2", "Token", None).check(), Ok(()));
    }

    #[test]
    fn each_rule_refuses_what_it_names() {
        let long = "x".repeat(61);
        for (bad, says) in [
            (secret("tavily_key", "Key", None), "capital letters"),
            (secret("2KEY", "Key", None), "capital letters"),
            (secret("A-B", "Key", None), "capital letters"),
            (secret("", "Key", None), "capital letters"),
            (secret("PLUGIN_DATA", "Key", None), "lulu sets it"),
            (secret("PLUGIN_ROOT", "Key", None), "lulu sets it"),
            (secret("PATH", "Key", None), "needs to run"),
            (secret("KEY", " ", None), "empty"),
            (secret("KEY", &long, None), "60 characters"),
            (secret("KEY", "two\nlines", None), "one line"),
            (secret("KEY", "Key", Some("http://app.tavily.com")), "https"),
            (
                secret("KEY", "Key", Some("app.tavily.com")),
                "not an address",
            ),
            (
                secret("KEY", "Key", Some("https://me:pw@app.tavily.com")),
                "password",
            ),
        ] {
            let error = bad.check().unwrap_err();
            assert!(error.contains(says), "{bad:?}: {error}");
        }
    }

    #[test]
    fn the_note_says_the_state_and_never_a_value() {
        let required = secret("KEY", "Tavily API key", None);
        assert_eq!(required.note(true), "key set: Tavily API key");
        assert_eq!(required.note(false), "key missing: Tavily API key");
        let optional = SecretFromStore {
            optional: true,
            ..required
        };
        assert_eq!(optional.note(false), "no key (optional): Tavily API key");
        assert_eq!(optional.note(true), "key set: Tavily API key");
        assert_eq!(
            optional.account("lulu-tavily/lulu-tavily"),
            "mcp:lulu-tavily/lulu-tavily:KEY"
        );
    }

    #[test]
    fn the_env_note_says_where_the_key_comes_from_and_never_a_value() {
        let required = secret("KEY", "Brave key", None);
        let ok = EnvSource::Variable("WORK_KEY".to_owned());
        assert_eq!(
            required.env_note(&ok, true),
            "key set: Brave key (from $WORK_KEY)"
        );
        assert_eq!(
            required.env_note(&ok, false),
            "key missing: Brave key (export $WORK_KEY before starting lulu)"
        );
        let optional = SecretFromStore {
            optional: true,
            ..required.clone()
        };
        assert_eq!(
            optional.env_note(&ok, false),
            "no key (optional): Brave key (from $WORK_KEY)"
        );
        let bad = EnvSource::Unusable("secret_env maps KEY to \"PATH\"".to_owned());
        let waiting = EnvSource::NotAllowed("KEY".to_owned());
        assert_eq!(
            required.env_note(&waiting, false),
            "key missing: Brave key (not read until you allow it: use $KEY)"
        );
        assert_eq!(
            optional.env_note(&waiting, false),
            "no key (optional): Brave key (not read until you allow it: use $KEY)"
        );
        assert_eq!(
            required.env_note(&bad, true),
            "key missing: Brave key (secret_env maps KEY to \"PATH\")"
        );
    }

    #[test]
    fn the_stanza_reads_with_optional_defaulting_to_false_and_refuses_unknown_fields() {
        let read: Vec<SecretDeclaration> = serde_json::from_str(
            r#"[{"server": "tavily", "env": "TAVILY_API_KEY", "label": "Tavily API key", "url": "https://app.tavily.com"},
                {"server": "tavily", "env": "OTHER", "label": "Other", "optional": true}]"#,
        )
        .unwrap();
        assert!(!read[0].optional);
        assert!(read[1].optional);
        assert_eq!(read[1].secret().env, "OTHER");
        assert!(serde_json::from_str::<Vec<SecretDeclaration>>(
            r#"[{"server": "s", "env": "K", "label": "L", "value": "sk-1"}]"#
        )
        .is_err());
    }

    /// The `secrets` stanza of `hooks.json`, as a plugin author validates it.
    #[test]
    fn the_golden_schema_of_the_secrets_stanza_matches_the_type() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../capabilities-core/golden/hooks_json/secrets.json");
        /// The `secrets` stanza: a list of secrets the plugin's servers are owed.
        #[derive(schemars::JsonSchema)]
        #[schemars(rename = "secrets")]
        #[expect(dead_code, reason = "only its schema is read")]
        struct Secrets(Vec<SecretDeclaration>);
        let schema = serde_json::to_value(schemars::schema_for!(Secrets)).unwrap();
        check_golden(&path, &render_golden(schema)).unwrap();
    }
}
