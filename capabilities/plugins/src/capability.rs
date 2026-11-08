use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, PoisonError, RwLock};

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, CapabilityKind, StatusRow};
use config::StorageDirs;

use crate::config_access::PluginsConfigExt as _;
use crate::discovery::{discover, Roots};
use crate::plugin::Found;
use crate::status::{state_of, status_rows, PluginState};
use crate::trust::hash_pinned;

/// What a scan found and the config said about it, shared by the capability
/// and everything that reads it. A reload replaces it whole.
#[derive(Default)]
struct PluginsState {
    found: RwLock<Vec<Found>>,
    off: RwLock<HashSet<String>>,
    pins: RwLock<HashMap<String, String>>,
    workspace_dirs: RwLock<Arc<[PathBuf]>>,
    /// The storage the agent was built with, when it was given one.
    resource_storage: RwLock<Option<StorageDirs>>,
}

/// The plugins capability: finds Agent Plugins folders and reports them. It
/// is registered after every other capability, so what it will run sees a
/// request each of them has edited.
#[derive(Clone, Default)]
pub struct PluginsCapability {
    state: Arc<PluginsState>,
    /// Where plugins live, when a client names it here; else the storage the
    /// agent was built with, else Lulu's home.
    storage: Option<StorageDirs>,
}

impl PluginsCapability {
    /// A capability that reads plugins under `dirs` instead of Lulu's home.
    #[must_use]
    pub fn with_storage(dirs: StorageDirs) -> Self {
        Self {
            state: Arc::default(),
            storage: Some(dirs),
        }
    }

    /// Every plugin the last scan found, in the order the dispatcher runs them:
    /// global before project, then by name.
    #[must_use]
    pub fn found(&self) -> Vec<Found> {
        self.state
            .found
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The state of `found` under the config the last [`Capability::configure`]
    /// read.
    #[must_use]
    pub fn state_of(&self, found: &Found) -> PluginState {
        let off = self
            .state
            .off
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let pins = self
            .state
            .pins
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        state_of(found, &off, &pins)
    }

    fn roots(&self) -> Roots {
        let workspace = self
            .state
            .workspace_dirs
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let given = self
            .state
            .resource_storage
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        match self.storage.clone().or(given) {
            Some(dirs) => Roots::in_storage(&dirs, &workspace),
            None => Roots::lulu(&workspace),
        }
    }
}

#[async_trait]
impl Capability for PluginsCapability {
    fn name(&self) -> &'static str {
        "plugins"
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Open
    }

    fn description(&self) -> &'static str {
        "Skills, MCP servers and hooks from plugin folders"
    }

    fn bind_resources(&self, resources: &capabilities_core::CapabilityResources) {
        *self
            .state
            .workspace_dirs
            .write()
            .unwrap_or_else(PoisonError::into_inner) = resources.workspace_dirs();
        *self
            .state
            .resource_storage
            .write()
            .unwrap_or_else(PoisonError::into_inner) = resources.storage().cloned();
    }

    /// Scan the plugin folders again and read the switches and pins. It only
    /// reads the file system, and creates the data folder of each plugin that
    /// is on: no process starts and nothing waits on the network. A folder is
    /// hashed only when the config pins it.
    fn configure(&self, cfg: &config::Config) {
        let off = cfg.plugins_off();
        let pins = cfg.plugins_trusted_pins();
        let mut found = discover(&self.roots());
        hash_pinned(&mut found, &pins);
        for entry in &found {
            let Some(plugin) = entry.plugin() else {
                continue;
            };
            if state_of(entry, &off, &pins) != PluginState::On {
                continue;
            }
            if let Err(error) = plugin.ensure_data_dir() {
                tracing::warn!(
                    plugin = %plugin.name,
                    error = %error,
                    "cannot create the plugin's data folder"
                );
            }
        }
        *self
            .state
            .found
            .write()
            .unwrap_or_else(PoisonError::into_inner) = found;
        *self
            .state
            .off
            .write()
            .unwrap_or_else(PoisonError::into_inner) = off;
        *self
            .state
            .pins
            .write()
            .unwrap_or_else(PoisonError::into_inner) = pins;
    }

    fn status_rows(&self, _ctx: &CapabilityContext) -> Vec<StatusRow> {
        let found = self
            .state
            .found
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let off = self
            .state
            .off
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let pins = self
            .state
            .pins
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        status_rows(&found, &off, &pins)
    }

    async fn shutdown(&self) {}
}
