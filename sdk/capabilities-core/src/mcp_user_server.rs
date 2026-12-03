//! The MCP server a user configured, as the one reader of it reads it.
//!
//! The capability reads the user's servers from `capabilities.mcp.configurations
//! .servers` and keeps only the ones it can run (or lists as refused). Which
//! name a plugin's main server goes by depends on those servers
//! ([`crate::mcp_server_name`]), and the agent, which reads the same entries as
//! plain JSON and never loads the capability, must agree with the capability on
//! which ones count. [`read_mcp_user_server`] is the one reader: the capability
//! builds its servers from what it returns, and a frontend asks
//! [`mcp_user_server_usable`] for a server that is not loaded, so the two agree
//! by construction.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::Value;

use crate::{server_name_problem, SecretFromStore};

/// Seconds a user's server has to start when its entry gives none.
pub const DEFAULT_MCP_STARTUP_TIMEOUT_SECS: u64 = 10;
/// Seconds a call to a user's server has when its entry gives none.
pub const DEFAULT_MCP_TOOL_TIMEOUT_SECS: u64 = 30;

fn default_startup_timeout_secs() -> u64 {
    DEFAULT_MCP_STARTUP_TIMEOUT_SECS
}

fn default_tool_timeout_secs() -> u64 {
    DEFAULT_MCP_TOOL_TIMEOUT_SECS
}

/// An MCP server entry of the user's config, with exactly the fields a person
/// can set. What only a plugin's server has (its plugin, folders, egress proxy,
/// aliases) is not here: the capability adds it for a plugin's server and
/// leaves it empty for this one.
///
/// `Debug` hides the values a person puts in an entry's own fields: a bearer
/// token, a header's value and an `env` value show as `[redacted]`, with the
/// names kept. A token placed in `args` or in a URL's query is not hidden: it
/// is part of the text those fields hold.
#[derive(Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", tag = "transport")]
#[allow(
    clippy::large_enum_variant,
    reason = "one per configured server, kept in a small map and cloned only into a connection"
)]
pub enum McpUserServer {
    /// A program lulu starts and speaks to over its standard streams.
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
        #[serde(default)]
        env_from: BTreeMap<String, String>,
        /// The variables the server wants a credential in, each read from the
        /// credential store (`mcp:<server>:<variable>`) as it spawns. The
        /// value wins over an `env_from` of the same name.
        #[serde(default)]
        secrets: Vec<SecretFromStore>,
        /// The folder the server starts in; the workspace's first folder when
        /// none is given.
        #[serde(default)]
        cwd: Option<PathBuf>,
        #[serde(default)]
        trusted: bool,
        #[serde(default = "default_startup_timeout_secs")]
        startup_timeout_secs: u64,
        #[serde(default = "default_tool_timeout_secs")]
        tool_timeout_secs: u64,
    },
    /// A server lulu calls over HTTP.
    Http {
        url: String,
        /// The bearer token itself; it wins over `bearer_token_env`.
        #[serde(default)]
        bearer_token: Option<String>,
        /// The name of the environment variable that holds the bearer token.
        #[serde(default)]
        bearer_token_env: Option<String>,
        #[serde(default)]
        headers: BTreeMap<String, String>,
        #[serde(default)]
        headers_from: BTreeMap<String, String>,
        #[serde(default)]
        trusted: bool,
        #[serde(default = "default_startup_timeout_secs")]
        startup_timeout_secs: u64,
        #[serde(default = "default_tool_timeout_secs")]
        tool_timeout_secs: u64,
    },
}

/// A map of names to values shown with its names and no values, for the
/// `Debug` of a server's `env` and `headers`.
pub struct KeysOnly<'a>(pub &'a BTreeMap<String, String>);

impl std::fmt::Debug for KeysOnly<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map()
            .entries(self.0.keys().map(|key| (key, "[redacted]")))
            .finish()
    }
}

impl std::fmt::Debug for McpUserServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stdio {
                command,
                args,
                env,
                env_from,
                secrets,
                cwd,
                trusted,
                startup_timeout_secs,
                tool_timeout_secs,
            } => f
                .debug_struct("Stdio")
                .field("command", command)
                .field("args", args)
                .field("env", &KeysOnly(env))
                .field("env_from", env_from)
                .field("secrets", secrets)
                .field("cwd", cwd)
                .field("trusted", trusted)
                .field("startup_timeout_secs", startup_timeout_secs)
                .field("tool_timeout_secs", tool_timeout_secs)
                .finish(),
            Self::Http {
                url,
                bearer_token,
                bearer_token_env,
                headers,
                headers_from,
                trusted,
                startup_timeout_secs,
                tool_timeout_secs,
            } => f
                .debug_struct("Http")
                .field("url", url)
                .field("bearer_token", &bearer_token.as_ref().map(|_| "[redacted]"))
                .field("bearer_token_env", bearer_token_env)
                .field("headers", &KeysOnly(headers))
                .field("headers_from", headers_from)
                .field("trusted", trusted)
                .field("startup_timeout_secs", startup_timeout_secs)
                .field("tool_timeout_secs", tool_timeout_secs)
                .finish(),
        }
    }
}

/// Read the configuration of a server the user named: `transport` of `stdio`
/// or `http`, every field of its shape present and of its type, and a
/// `secrets` list that keeps its rules ([`SecretFromStore::check`], a variable
/// `env` also sets, one named twice). The error says why the entry cannot be
/// used.
///
/// The name is not judged here: [`server_name_problem`] is, and the capability
/// lists a server of a refused name instead of dropping it.
///
/// # Errors
/// The entry has no readable `transport`, a field is missing or of the wrong
/// type, or the `secrets` break a rule.
pub fn read_mcp_user_server(entry: &Value) -> Result<McpUserServer, String> {
    let server = McpUserServer::deserialize(entry).map_err(|error| error.to_string())?;
    if let McpUserServer::Stdio { secrets, env, .. } = &server {
        if let Some(problem) = secrets_problem(secrets, env) {
            return Err(problem);
        }
    }
    Ok(server)
}

/// Why the secrets a server the user configured declares cannot be used: one
/// breaks a rule of [`SecretFromStore::check`], names a variable the server's
/// literal `env` sets, or is named twice.
fn secrets_problem(secrets: &[SecretFromStore], env: &BTreeMap<String, String>) -> Option<String> {
    let mut seen = HashSet::new();
    secrets.iter().find_map(|secret| {
        if let Err(why) = secret.check() {
            return Some(format!("secret {}: {why}", secret.env));
        }
        if env.contains_key(&secret.env) {
            return Some(format!(
                "secret {} is also set in env, so it cannot come from the credential store",
                secret.env
            ));
        }
        (!seen.insert(secret.env.as_str()))
            .then(|| format!("secret {} is declared twice", secret.env))
    })
}

/// Whether the MCP capability runs the server the user configured as `id` with
/// `entry`: its name can be a part of a tool's name and its entry can be read
/// ([`read_mcp_user_server`]). Only such a server can displace a plugin's main
/// server from its short name.
#[must_use]
pub fn mcp_user_server_usable(id: &str, entry: &Value) -> bool {
    server_name_problem(id).is_none() && read_mcp_user_server(entry).is_ok()
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::{
        mcp_user_server_usable, read_mcp_user_server, McpUserServer,
        DEFAULT_MCP_STARTUP_TIMEOUT_SECS, DEFAULT_MCP_TOOL_TIMEOUT_SECS,
    };

    fn stdio(extra: Value) -> Value {
        let mut entry = json!({"transport": "stdio", "command": "x"});
        entry
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        entry
    }

    fn http(extra: Value) -> Value {
        let mut entry = json!({"transport": "http", "url": "https://example.com/mcp"});
        entry
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        entry
    }

    #[test]
    fn an_entry_with_a_transport_and_its_required_field_is_usable() {
        assert!(mcp_user_server_usable("fs", &stdio(json!({}))));
        assert!(mcp_user_server_usable("remote", &http(json!({}))));
    }

    #[test]
    fn an_entry_that_gives_no_timeout_gets_the_defaults() {
        let Ok(McpUserServer::Stdio {
            startup_timeout_secs,
            tool_timeout_secs,
            ..
        }) = read_mcp_user_server(&stdio(json!({})))
        else {
            panic!("a stdio entry");
        };
        assert_eq!(startup_timeout_secs, DEFAULT_MCP_STARTUP_TIMEOUT_SECS);
        assert_eq!(tool_timeout_secs, DEFAULT_MCP_TOOL_TIMEOUT_SECS);
        let Ok(McpUserServer::Http {
            startup_timeout_secs,
            tool_timeout_secs,
            ..
        }) = read_mcp_user_server(&http(json!({"tool_timeout_secs": 5})))
        else {
            panic!("an http entry");
        };
        assert_eq!(startup_timeout_secs, DEFAULT_MCP_STARTUP_TIMEOUT_SECS);
        assert_eq!(tool_timeout_secs, 5);
    }

    #[test]
    fn an_entry_the_capability_cannot_read_is_not() {
        let no_transport = json!({"command": "x"});
        assert!(read_mcp_user_server(&no_transport).is_err());
        assert!(!mcp_user_server_usable("fs", &no_transport));
        assert!(read_mcp_user_server(&json!({"transport": "stdio"})).is_err());
        assert!(read_mcp_user_server(&json!({"transport": "ssh", "command": "x"})).is_err());
        assert!(read_mcp_user_server(&json!({"transport": "http", "url": 3})).is_err());
        assert!(read_mcp_user_server(&json!("stdio")).is_err());
    }

    /// Each optional field of a shape, given a value of the wrong type, makes
    /// the entry unreadable (a missing field is the default; a wrong one is not
    /// ignored).
    #[test]
    fn a_field_of_the_wrong_type_is_refused_for_every_optional_field() {
        let wrong = json!({"a": 1});
        for field in [
            "args",
            "env",
            "env_from",
            "secrets",
            "cwd",
            "trusted",
            "startup_timeout_secs",
            "tool_timeout_secs",
        ] {
            let entry = stdio(json!({ field: wrong.clone() }));
            assert!(read_mcp_user_server(&entry).is_err(), "stdio {field}");
        }
        for field in [
            "bearer_token",
            "bearer_token_env",
            "headers",
            "headers_from",
            "trusted",
            "startup_timeout_secs",
            "tool_timeout_secs",
        ] {
            let entry = http(json!({ field: wrong.clone() }));
            assert!(read_mcp_user_server(&entry).is_err(), "http {field}");
        }
        // A negative or fractional timeout is no `u64`; a `null` timeout is no
        // number either, while a `null` optional is the field left out.
        assert!(read_mcp_user_server(&stdio(json!({"tool_timeout_secs": -1}))).is_err());
        assert!(read_mcp_user_server(&stdio(json!({"startup_timeout_secs": null}))).is_err());
        assert!(read_mcp_user_server(&stdio(json!({"cwd": null}))).is_ok());
        assert!(read_mcp_user_server(&http(json!({"bearer_token": null}))).is_ok());
    }

    #[test]
    fn a_secret_that_breaks_a_rule_is_a_problem() {
        let entry = |secrets: Value, env: Value| stdio(json!({"secrets": secrets, "env": env}));
        let good = json!([{"env": "TAVILY_API_KEY", "label": "Tavily API key"}]);
        assert!(read_mcp_user_server(&entry(good.clone(), json!({}))).is_ok());
        assert!(
            read_mcp_user_server(&entry(good, json!({"TAVILY_API_KEY": "x"})))
                .is_err_and(|why| why.contains("also set in env"))
        );
        let twice = json!([
            {"env": "A_KEY", "label": "A"},
            {"env": "A_KEY", "label": "A"}
        ]);
        assert!(read_mcp_user_server(&entry(twice, json!({})))
            .is_err_and(|why| why.contains("declared twice")));
        let shaped = json!([{"env": "lower", "label": "A"}]);
        assert!(read_mcp_user_server(&entry(shaped, json!({}))).is_err());
    }

    #[test]
    fn a_name_that_cannot_be_a_part_of_a_tools_name_is_not_usable() {
        let entry = stdio(json!({}));
        for name in ["acme_", "_acme", "acme.", "a__b", ""] {
            assert!(!mcp_user_server_usable(name, &entry), "{name:?}");
        }
        assert!(mcp_user_server_usable("acme-2", &entry));
    }

    /// A server in a log line or a failed assertion says its names and never
    /// its values: no bearer token, no header's value, no `env` value.
    #[test]
    fn debug_never_prints_a_token_a_header_value_or_an_env_value() {
        let remote = read_mcp_user_server(&http(json!({
            "bearer_token": "tok-SECRET-1",
            "headers": {"X-Api-Key": "hdr-SECRET-2"},
            "headers_from": {"X-Other": "OTHER_VAR"},
        })))
        .unwrap();
        let local = read_mcp_user_server(&stdio(json!({
            "env": {"API_KEY": "env-SECRET-3"},
            "env_from": {"FROM_ENV": "HOST_VAR"},
        })))
        .unwrap();
        let shown = format!("{remote:?} {remote:#?} {local:?} {local:#?}");
        for secret in ["tok-SECRET-1", "hdr-SECRET-2", "env-SECRET-3"] {
            assert!(!shown.contains(secret), "{secret} in {shown}");
        }
        for kept in [
            "Http",
            "Stdio",
            "https://example.com/mcp",
            "X-Api-Key",
            "API_KEY",
            "[redacted]",
            "HOST_VAR",
            "OTHER_VAR",
        ] {
            assert!(shown.contains(kept), "{kept} missing from {shown}");
        }
        // No token is no `[redacted]` claim: the absence shows.
        let bare = read_mcp_user_server(&http(json!({}))).unwrap();
        assert!(format!("{bare:?}").contains("bearer_token: None"));
    }
}
