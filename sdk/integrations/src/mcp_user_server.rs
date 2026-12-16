//! The MCP server a user configured, as the one reader of it reads it.
//!
//! The capability reads the user's servers from `capabilities.mcp.configurations
//! .servers` and keeps only the ones it can run (or lists as refused). Which
//! name a plugin's main server goes by depends on those servers
//! ([`mcp_server_name`](tool_types::mcp_server_name)), and the agent, which
//! reads the same entries as plain JSON and never loads the capability, must
//! agree with the capability on which ones count. [`read_mcp_user_server`] is
//! the one reader: the capability builds its servers from what it returns, and
//! a frontend asks [`mcp_user_server_usable`] for a server that is not loaded,
//! so the two agree by construction.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::Value;

use crate::error::McpUserServerError;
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
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_map()
            .entries(self.0.keys().map(|key| (key, "[redacted]")))
            .finish()
    }
}

impl std::fmt::Debug for McpUserServer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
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
            } => formatter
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
            } => formatter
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
pub fn read_mcp_user_server(entry: &Value) -> Result<McpUserServer, McpUserServerError> {
    let server = McpUserServer::deserialize(entry).map_err(McpUserServerError::Entry)?;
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
fn secrets_problem(
    secrets: &[SecretFromStore],
    env: &BTreeMap<String, String>,
) -> Option<McpUserServerError> {
    let mut seen = HashSet::new();
    secrets.iter().find_map(|secret| {
        if let Err(error) = secret.check() {
            return Some(McpUserServerError::Secret {
                env: secret.env.clone(),
                error,
            });
        }
        if env.contains_key(&secret.env) {
            return Some(McpUserServerError::SetInEnv {
                env: secret.env.clone(),
            });
        }
        (!seen.insert(secret.env.as_str())).then(|| McpUserServerError::DeclaredTwice {
            env: secret.env.clone(),
        })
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
mod tests;
