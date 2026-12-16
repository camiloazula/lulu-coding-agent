//! What the plugins capability provides to the others: the skill roots and
//! MCP servers of the plugins that are on, and the canonical tools they claim.

use std::path::PathBuf;
use std::sync::Arc;

use capabilities_core::{
    CanonicalTool, EgressProxy, EgressProxyHost, PluginMcpServer, PluginMcpServers,
    PluginMcpTransport, PluginSkillRoot, PluginSkillRoots, ToolClaim, ToolClaims, WithheldTool,
};
use config::StorageDirs;

use super::PluginsCapability;
impl PluginSkillRoots for PluginsCapability {
    fn skill_roots(&self, cfg: &config::Config) -> Vec<PluginSkillRoot> {
        crate::skill_roots::skill_roots(cfg, &self.roots())
    }
}

impl ToolClaims for PluginsCapability {
    fn claims(
        &self,
        cfg: &config::Config,
        workspace_dirs: &[PathBuf],
        storage: Option<&StorageDirs>,
    ) -> Vec<ToolClaim> {
        crate::tool_claims::claims(cfg, &self.roots_with(workspace_dirs, storage))
            .into_iter()
            .map(|(_, claim)| claim)
            .collect()
    }

    fn choose(
        &self,
        cfg: &mut config::Config,
        workspace_dirs: &[PathBuf],
        tool: CanonicalTool,
        plugin: Option<&str>,
    ) -> bool {
        crate::tool_claims::choose(cfg, &self.roots_in(workspace_dirs), tool, plugin)
    }
}

impl PluginMcpServers for PluginsCapability {
    fn mcp_servers(&self, cfg: &config::Config) -> Vec<PluginMcpServer> {
        let mut servers = Vec::new();
        let claims = crate::tool_claims::claims(cfg, &self.roots());
        // A server runs only once its plugin's data folder exists, and MCP
        // starts it in the background right after this returns, ahead of this
        // capability's own `configure` (it is configured last). A folder that
        // cannot be made stops the stdio servers at their spawn, which says so
        // on each server's row.
        for mut plugin in crate::skill_roots::plugins_with_servers(cfg, &self.roots()) {
            if let Err(error) = plugin.ensure_data_dir() {
                tracing::warn!(
                    plugin = %plugin.name,
                    error = %error,
                    "cannot create the plugin's data folder"
                );
            }
            // The server a plugin asked to have guarded gets the way to the
            // proxy. The proxy itself starts when that server spawns.
            if let Some(stanza) = plugin.hooks.egress_proxy.clone() {
                let host: Arc<dyn EgressProxyHost> = self.state.egress.clone();
                for server in &mut plugin.mcp_servers {
                    if let PluginMcpTransport::Stdio { egress, .. } = &mut server.transport {
                        if server.name == stanza.server {
                            *egress = Some(EgressProxy::new(stanza.how.clone(), Arc::clone(&host)));
                        }
                    }
                }
            }
            // The server that serves a canonical name the plugin owns gets
            // the alias; a shadowed claimant's server gets none.
            let owned: Vec<CanonicalTool> =
                crate::tool_claims::owned_by(&claims, &plugin.name).collect();
            // The tool an alias names for a name the config switches off, or
            // that another plugin owns, is withheld on its server under every
            // name: there is one way to search.
            let withheld: Vec<(String, WithheldTool)> =
                crate::tool_claims::withheld_by(&claims, &plugin)
                    .map(|(server, tool, reason)| {
                        (
                            server.to_owned(),
                            WithheldTool {
                                tool: tool.to_owned(),
                                reason,
                            },
                        )
                    })
                    .collect();
            for server in &mut plugin.mcp_servers {
                server.aliases = plugin
                    .hooks
                    .tools
                    .iter()
                    .filter(|alias| alias.server == server.name && owned.contains(&alias.canonical))
                    .cloned()
                    .collect();
                server.withheld_tools = withheld
                    .iter()
                    .filter(|(of, _)| *of == server.name)
                    .map(|(_, held)| held.clone())
                    .collect();
            }
            // Each server gets the secrets the plugin declares for it; MCP
            // reads their values from the credential store as it spawns.
            for server in &mut plugin.mcp_servers {
                if let PluginMcpTransport::Stdio { secrets, .. } = &mut server.transport {
                    *secrets = plugin
                        .hooks
                        .secrets
                        .iter()
                        .filter(|declared| declared.server == server.name)
                        .map(capabilities_core::SecretDeclaration::secret)
                        .collect();
                }
            }
            // Each stdio server starts in the OS sandbox, but one the plugin
            // declared outside it (a browser, which runs its own). The
            // settings are `cfg`'s: MCP spawns ahead of this capability's own
            // `configure`.
            let sandbox = (!self.unsandboxed)
                .then(|| capabilities_core::sandbox::Settings::from_config(cfg))
                .filter(|settings| {
                    settings.enabled && capabilities_core::sandbox::PLATFORM_HAS_SANDBOX
                });
            for server in &mut plugin.mcp_servers {
                let outside = plugin
                    .hooks
                    .outside_sandbox
                    .iter()
                    .any(|declared| declared.server == server.name);
                if let PluginMcpTransport::Stdio {
                    root,
                    data,
                    sandbox: slot,
                    ..
                } = &mut server.transport
                {
                    if let (Some(settings), false) = (&sandbox, outside) {
                        *slot = Some(spawn_sandbox(settings.clone(), root.clone(), data.clone()));
                    }
                }
            }
            servers.extend(plugin.mcp_servers);
        }
        servers
    }
}

/// How a plugin's stdio server in `root`, with its data in `data`, starts in
/// the OS sandbox under `settings`: it reads its folder, writes its data
/// folder and may use the network (a server reaches its service; the egress
/// proxy filters a browser's). The key changes with what the plan reads from
/// the settings, so a change of them restarts the server.
fn spawn_sandbox(
    settings: capabilities_core::sandbox::Settings,
    root: PathBuf,
    data: PathBuf,
) -> capabilities_core::SpawnSandbox {
    let key = format!(
        "sandbox credentials {}",
        if settings.secrets {
            "hidden"
        } else {
            "readable"
        }
    );
    let access = capability_io::sandbox::ProgramAccess {
        reads: vec![root],
        cache: Some(data.join(".cache")),
        writes: vec![data],
        network: true,
    };
    capabilities_core::SpawnSandbox::new(key, move |command, args| {
        let launch = capability_io::sandbox::Launch::program(command, args, &access, &settings)
            .map_err(capabilities_core::SpawnError::new)?;
        Ok(launch.map(|launch| capabilities_core::SandboxedSpawn {
            program: launch.launcher().to_path_buf(),
            env: launch.env(),
            failure_mark: launch.failure_mark(),
        }))
    })
}
