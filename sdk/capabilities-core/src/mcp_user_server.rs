//! Whether an MCP server the user configured is one the MCP capability uses.
//!
//! The capability reads the user's servers from `capabilities.mcp.configurations
//! .servers` and keeps only the ones it can run (or lists as refused). Which
//! name a plugin's main server goes by depends on those servers
//! ([`crate::mcp_server_name`]), and the agent, which reads the same entries as
//! plain JSON and never loads the capability, must agree with the capability on
//! which ones count. This is the one place that says: the capability asks it as
//! it reads the entries, and a frontend asks it for a server that is not loaded.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::Value;

use crate::{server_name_problem, SecretFromStore};

/// The fields of an entry that decide whether it can be read, as the MCP
/// capability's server configuration types them. Fields the capability never
/// reads from a file are left out. The capability's own tests hold the two to
/// the same entries.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case", tag = "transport")]
#[allow(
    dead_code,
    reason = "the fields are read to check the entry, never used"
)]
enum Entry {
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
        #[serde(default)]
        env_from: BTreeMap<String, String>,
        #[serde(default)]
        secrets: Vec<SecretFromStore>,
        #[serde(default)]
        cwd: Option<PathBuf>,
        #[serde(default)]
        trusted: bool,
        #[serde(default)]
        startup_timeout_secs: u64,
        #[serde(default)]
        tool_timeout_secs: u64,
    },
    Http {
        url: String,
        #[serde(default)]
        bearer_token: Option<String>,
        #[serde(default)]
        bearer_token_env: Option<String>,
        #[serde(default)]
        headers: BTreeMap<String, String>,
        #[serde(default)]
        headers_from: BTreeMap<String, String>,
        #[serde(default)]
        trusted: bool,
        #[serde(default)]
        startup_timeout_secs: u64,
        #[serde(default)]
        tool_timeout_secs: u64,
    },
}

/// Why the capability cannot use `entry`, the configuration of a server the
/// user named: no `transport` of `stdio` or `http`, a field missing or of the
/// wrong type, or a `secrets` list that breaks a rule
/// ([`SecretFromStore::check`], a variable `env` also sets, one named twice).
/// `None` for an entry it can read.
///
/// The name is not judged here: [`server_name_problem`] is, and the capability
/// lists a server of a refused name instead of dropping it.
#[must_use]
pub fn mcp_entry_problem(entry: &Value) -> Option<String> {
    match Entry::deserialize(entry) {
        Err(error) => Some(error.to_string()),
        Ok(Entry::Stdio { secrets, env, .. }) => mcp_secrets_problem(&secrets, &env),
        Ok(Entry::Http { .. }) => None,
    }
}

/// Why the secrets a server the user configured declares cannot be used: one
/// breaks a rule of [`SecretFromStore::check`], names a variable the server's
/// literal `env` sets, or is named twice.
#[must_use]
pub fn mcp_secrets_problem(
    secrets: &[SecretFromStore],
    env: &BTreeMap<String, String>,
) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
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
/// `entry`: its name can be a part of a tool's name and its entry can be read.
/// Only such a server can displace a plugin's main server from its short name.
#[must_use]
pub fn mcp_user_server_usable(id: &str, entry: &Value) -> bool {
    server_name_problem(id).is_none() && mcp_entry_problem(entry).is_none()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{mcp_entry_problem, mcp_user_server_usable};

    #[test]
    fn an_entry_with_a_transport_and_its_required_field_is_usable() {
        assert!(mcp_user_server_usable(
            "fs",
            &json!({"transport": "stdio", "command": "x"})
        ));
        assert!(mcp_user_server_usable(
            "remote",
            &json!({"transport": "http", "url": "https://example.com/mcp"})
        ));
    }

    #[test]
    fn an_entry_the_capability_cannot_read_is_not() {
        let no_transport = json!({"command": "x"});
        assert!(mcp_entry_problem(&no_transport).is_some());
        assert!(!mcp_user_server_usable("fs", &no_transport));
        assert!(mcp_entry_problem(&json!({"transport": "stdio"})).is_some());
        assert!(mcp_entry_problem(&json!({"transport": "ssh", "command": "x"})).is_some());
        assert!(mcp_entry_problem(&json!({"transport": "http", "url": 3})).is_some());
        assert!(mcp_entry_problem(&json!("stdio")).is_some());
    }

    #[test]
    fn a_secret_that_breaks_a_rule_is_a_problem() {
        let entry = |secrets: serde_json::Value, env: serde_json::Value| json!({"transport": "stdio", "command": "x", "secrets": secrets, "env": env});
        let good = json!([{"env": "TAVILY_API_KEY", "label": "Tavily API key"}]);
        assert_eq!(mcp_entry_problem(&entry(good.clone(), json!({}))), None);
        assert!(
            mcp_entry_problem(&entry(good, json!({"TAVILY_API_KEY": "x"})))
                .is_some_and(|why| why.contains("also set in env"))
        );
        let twice = json!([
            {"env": "A_KEY", "label": "A"},
            {"env": "A_KEY", "label": "A"}
        ]);
        assert!(mcp_entry_problem(&entry(twice, json!({})))
            .is_some_and(|why| why.contains("declared twice")));
        let shaped = json!([{"env": "lower", "label": "A"}]);
        assert!(mcp_entry_problem(&entry(shaped, json!({}))).is_some());
    }

    #[test]
    fn a_name_that_cannot_be_a_part_of_a_tools_name_is_not_usable() {
        let entry = json!({"transport": "stdio", "command": "x"});
        for name in ["acme_", "_acme", "acme.", "a__b", ""] {
            assert!(!mcp_user_server_usable(name, &entry), "{name:?}");
        }
        assert!(mcp_user_server_usable("acme-2", &entry));
    }
}
