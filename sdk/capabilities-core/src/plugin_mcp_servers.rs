//! The MCP servers plugins add, handed from the plugins capability to the MCP
//! capability without either depending on the other.
//!
//! The plugins capability contributes a [`PluginMcpServers`]
//! ([`Capability::plugin_mcp_servers`](crate::Capability::plugin_mcp_servers));
//! bundle assembly puts it in [`CapabilityResources`](crate::CapabilityResources)
//! and the MCP capability binds it. The plugins capability has already decided
//! which plugins count (on, and trusted), parsed each `mcp.json`, expanded the
//! placeholders and checked that no program or folder leaves the plugin, so the
//! MCP capability starts what it is given and does not read a plugin again.

use std::collections::BTreeMap;
use std::path::PathBuf;

/// How one plugin server is reached. Every path is absolute and every
/// placeholder is expanded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginMcpTransport {
    /// A program the MCP capability spawns.
    Stdio {
        /// A bare name found on `PATH`, or the absolute path of a program
        /// inside the plugin.
        command: String,
        args: Vec<String>,
        /// Includes `PLUGIN_ROOT` and `PLUGIN_DATA`.
        env: BTreeMap<String, String>,
        /// Inside the plugin's folder or its data folder.
        cwd: PathBuf,
        /// The plugin's folder: `command`, when it is a path, stays in it.
        root: PathBuf,
        /// The plugin's data folder: `cwd` stays in it or in `root`. The
        /// MCP capability checks both again, links resolved, each time it
        /// spawns the server, since the loader saw the folder earlier.
        data: PathBuf,
        /// Asked each time the server is about to spawn: an `Err` says why it
        /// must not (the plugin changed since it was trusted), and is what the
        /// server's status shows. `None` for a plugin that needs no check.
        guard: Option<SpawnGuard>,
    },
    /// A streamable-HTTP endpoint: absolute, `https` unless loopback.
    Http {
        url: String,
        /// Sent as given; they carry no secret.
        headers: BTreeMap<String, String>,
    },
}

/// A question asked just before a plugin's stdio server spawns. Two guards
/// are equal when their keys are, whatever they ask: a rescan that makes a new
/// guard with the same key (the plugin's pin) does not restart the server,
/// and a guard with a new key (the plugin trusted to new content) does.
#[derive(Clone)]
pub struct SpawnGuard {
    key: String,
    check: std::sync::Arc<dyn Fn() -> Result<(), String> + Send + Sync>,
}

impl SpawnGuard {
    #[must_use]
    pub fn new(
        key: impl Into<String>,
        check: impl Fn() -> Result<(), String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            check: std::sync::Arc::new(check),
        }
    }

    /// `Ok` when the server may spawn; else why not, in words to show.
    ///
    /// # Errors
    ///
    /// The plugin may no longer run.
    pub fn check(&self) -> Result<(), String> {
        (self.check)()
    }
}

impl std::fmt::Debug for SpawnGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SpawnGuard").field(&self.key).finish()
    }
}

impl PartialEq for SpawnGuard {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for SpawnGuard {}

/// One server a plugin's `mcp.json` declares and the loader accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginMcpServer {
    /// The plugin's name, shown as the source of the server.
    pub plugin: String,
    /// The server's name inside the plugin's `mcpServers`.
    pub name: String,
    pub transport: PluginMcpTransport,
}

impl PluginMcpServer {
    /// The name the server goes by among the configured servers:
    /// `<plugin>/<server>`, so it never shadows one the user configured.
    #[must_use]
    pub fn id(&self) -> String {
        format!("{}/{}", self.plugin, self.name)
    }
}

/// The servers plugins add under a config.
pub trait PluginMcpServers: Send + Sync {
    /// The servers of the plugins that are on and trusted under `cfg`, in
    /// plugin order (global before project, each by name) and the order
    /// each `mcp.json` lists its servers in. A plugin that is off, untrusted, shadowed or rejected, or whose
    /// `mcp.json` is invalid, contributes none; an entry the loader refused is
    /// not here (the plugin's row says why). Each plugin's data folder exists
    /// when this returns.
    ///
    /// The answer follows `cfg` and the disk, not what the plugins capability
    /// last configured, so MCP gets it right in the same rebuild as a switch
    /// even though plugins is configured after it.
    fn mcp_servers(&self, cfg: &config::Config) -> Vec<PluginMcpServer>;
}
