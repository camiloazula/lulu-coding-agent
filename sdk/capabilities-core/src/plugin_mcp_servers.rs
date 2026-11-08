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
    },
    /// A streamable-HTTP endpoint: absolute, `https` unless loopback.
    Http {
        url: String,
        /// Sent as given; they carry no secret.
        headers: BTreeMap<String, String>,
    },
}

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
