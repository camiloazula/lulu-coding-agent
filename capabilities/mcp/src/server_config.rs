use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use serde_json::Value;

use super::{
    CONFIG_SERVERS, DEFAULT_STARTUP_TIMEOUT_SECS, DEFAULT_TOOL_TIMEOUT_SECS, MCP_CAPABILITY,
};

pub(super) fn file_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for byte in path.to_string_lossy().as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(char::from(*byte));
            }
            other => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{other:02X}");
            }
        }
    }
    out
}

pub(super) fn parse_server_configs(cfg: &config::Config) -> BTreeMap<String, ServerConfig> {
    if !cfg.capability_enabled(MCP_CAPABILITY) {
        return BTreeMap::new();
    }
    cfg.capabilities
        .get(MCP_CAPABILITY)
        .and_then(|entry| entry.configurations.get(CONFIG_SERVERS))
        .and_then(Value::as_object)
        .map(|servers| {
            servers
                .iter()
                .filter_map(|(id, value)| {
                    serde_json::from_value::<ServerConfig>(value.clone())
                        .map(|server| (id.clone(), server))
                        .map_err(|error| {
                            tracing::warn!(
                                mcp.server = id.as_str(),
                                error = %error,
                                "ignoring invalid MCP server config"
                            );
                        })
                        .ok()
                })
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[serde(tag = "transport")]
pub(super) enum ServerConfig {
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
        #[serde(default)]
        env_from: BTreeMap<String, String>,
        #[serde(default)]
        trusted: bool,
        #[serde(default = "default_startup_timeout_secs")]
        startup_timeout_secs: u64,
        #[serde(default = "default_tool_timeout_secs")]
        tool_timeout_secs: u64,
    },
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

fn default_startup_timeout_secs() -> u64 {
    DEFAULT_STARTUP_TIMEOUT_SECS
}

fn default_tool_timeout_secs() -> u64 {
    DEFAULT_TOOL_TIMEOUT_SECS
}

impl ServerConfig {
    pub(super) fn trusted(&self) -> bool {
        match self {
            Self::Stdio { trusted, .. } | Self::Http { trusted, .. } => *trusted,
        }
    }

    pub(super) fn startup_timeout(&self) -> Duration {
        Duration::from_secs(match self {
            Self::Stdio {
                startup_timeout_secs,
                ..
            }
            | Self::Http {
                startup_timeout_secs,
                ..
            } => (*startup_timeout_secs).max(1),
        })
    }

    pub(super) fn tool_timeout(&self) -> Duration {
        Duration::from_secs(match self {
            Self::Stdio {
                tool_timeout_secs, ..
            }
            | Self::Http {
                tool_timeout_secs, ..
            } => (*tool_timeout_secs).max(1),
        })
    }

    pub(super) fn transport_name(&self) -> &'static str {
        match self {
            Self::Stdio { .. } => "stdio",
            Self::Http { .. } => "http",
        }
    }
}
