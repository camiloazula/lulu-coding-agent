//! A plugin the loader found: what it declares, and every rung of the failure
//! ladder it landed on.

use std::path::PathBuf;

use capabilities_core::plugin_wire::HookPoint;

use crate::hooks::{GateRefusals, PluginHooks};
use crate::manifest::Manifest;

/// Where a plugin lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scope {
    /// `~/.lulu/plugins/<name>`: trusted.
    Global,
    /// `<workspace>/.lulu/plugins/<name>`: asks before it loads.
    Project,
}

impl Scope {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project => "project",
        }
    }
}

/// The rungs of the spec's failure ladder, from the one that stops the whole
/// plugin to the one that stops nothing. "Not an error" has no rung: nothing
/// is recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Rung {
    /// The plugin is refused: nothing of it is discovered or run.
    Rejected,
    /// Something was ignored, and the plugin loads.
    Reported,
    /// One component type is off; the others load.
    TypeInvalid,
    /// A gate entry was refused: the plugin's gate denies every call in that
    /// phase.
    GateClosed,
    /// One item was skipped; its siblings load.
    Skipped,
}

impl Rung {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rejected => "rejected",
            Self::Reported => "reported",
            Self::TypeInvalid => "type invalid",
            Self::GateClosed => "gate closed",
            Self::Skipped => "skipped",
        }
    }
}

/// What a finding is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Component {
    Manifest,
    Skills,
    Mcp,
    Hooks,
    /// Another client's namespace: an `extensions` entry or a folder.
    Namespace,
}

/// One thing the loader reported about a plugin that loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub rung: Rung,
    pub component: Component,
    pub message: String,
}

/// A plugin that loaded, on every rung but the first.
#[derive(Debug, Clone)]
pub struct Plugin {
    pub name: String,
    /// The plugin's folder, `${PLUGIN_ROOT}`.
    pub dir: PathBuf,
    pub scope: Scope,
    pub manifest: Manifest,
    /// The hooks that loaded and the entries that were refused. Empty when
    /// the declaration was invalid or there is none.
    pub hooks: PluginHooks,
    /// Per gate phase: set when that gate must deny every call.
    pub gate_refusals: GateRefusals,
    /// `skills/`, when it is a folder inside the plugin.
    pub skills_dir: Option<PathBuf>,
    /// The skills in `skills/` that passed the skill file's rules, by name.
    /// Each one that did not is a [`Rung::Skipped`] finding of
    /// [`Component::Skills`].
    pub skills: Vec<String>,
    /// `mcp.json`, when it is a file inside the plugin and its `$schema`
    /// version is the manifest's.
    pub mcp_file: Option<PathBuf>,
    /// The servers of `mcp.json` that passed the loader, in the order the file lists them.
    /// Each one that did not is a [`Rung::Skipped`] finding of
    /// [`Component::Mcp`]. Empty when `mcp.json` is invalid or missing.
    pub mcp_servers: Vec<capabilities_core::PluginMcpServer>,
    /// Every report, skip and refusal, in the order the loader met them.
    pub findings: Vec<Finding>,
    /// Other clients' namespaces carried: `extensions` entries and top-level
    /// reverse-domain folders, sorted, once each.
    pub other_namespaces: Vec<String>,
    /// The hash of a project plugin the config pins, taken by
    /// [`crate::trust::hash_pinned`] when the plugins are scanned; `None` for
    /// a global plugin, an unpinned one, or a folder too large to hash (it
    /// can then never be trusted).
    pub content_hash: Option<String>,
    /// What a cheap look at the folder saw just before it was hashed, for a
    /// project plugin the config pins ([`crate::trust::PinWatch`] compares
    /// against it before a hook runs or a server starts).
    pub(crate) pin_seen: Option<crate::trust::Fingerprint>,
}

impl Plugin {
    /// The findings on `rung`.
    pub fn findings_on(&self, rung: Rung) -> impl Iterator<Item = &Finding> {
        self.findings
            .iter()
            .filter(move |finding| finding.rung == rung)
    }

    /// The refusal that makes `phase` deny, if there is one.
    #[must_use]
    pub fn gate_refusal(&self, phase: HookPoint) -> Option<&str> {
        self.gate_refusals
            .for_phase(phase)
            .map(|refusal| refusal.reason.as_str())
    }

    /// The variables removed from a hook's environment: `store_named` (what
    /// the credential store names, `Config::secret_env_vars`) and each
    /// variable the plugin's `secrets` stanza declares, so a hook never sees
    /// a key meant for one of its servers, even one lulu's own environment
    /// happens to hold.
    #[must_use]
    pub fn secret_env(&self, store_named: &[String]) -> Vec<String> {
        let mut names = store_named.to_vec();
        for declared in &self.hooks.secrets {
            if !names.contains(&declared.env) {
                names.push(declared.env.clone());
            }
        }
        names
    }

    /// The secrets each of its servers is owed from the credential store, by
    /// server (`<plugin>/<server>`): the key rows a frontend lists. A
    /// declaration that cannot be used is left out.
    #[must_use]
    pub fn server_secrets(&self) -> Vec<capabilities_core::ServerSecrets> {
        let mut by_server: Vec<(&str, Vec<capabilities_core::SecretFromStore>)> = Vec::new();
        for declared in &self.hooks.secrets {
            let secret = declared.secret();
            match by_server
                .iter_mut()
                .find(|(server, _)| *server == declared.server)
            {
                Some((_, list)) => list.push(secret),
                None => by_server.push((declared.server.as_str(), vec![secret])),
            }
        }
        by_server
            .into_iter()
            .filter_map(|(server, list)| {
                capabilities_core::ServerSecrets::of_plugin(&self.name, server, list)
            })
            .collect()
    }

    /// What a frontend shows as the phase word while the hook for `point`
    /// runs past 300 ms: its `status_message`, else `<plugin> · <hook>`.
    #[must_use]
    pub fn hook_label(&self, point: HookPoint) -> String {
        self.hooks
            .entries
            .get(&point)
            .and_then(|spec| spec.status_message.clone())
            .unwrap_or_else(|| format!("{} · {}", self.name, point.as_str()))
    }

    /// How many hooks it declares (and the loader accepted).
    #[must_use]
    pub fn hook_count(&self) -> usize {
        self.hooks.entries.len()
    }

    /// `${PLUGIN_ROOT}`.
    #[must_use]
    pub fn plugin_root(&self) -> &std::path::Path {
        self.manifest.plugin_root()
    }

    /// `${PLUGIN_DATA}`.
    #[must_use]
    pub fn plugin_data(&self) -> &std::path::Path {
        self.manifest.plugin_data()
    }

    /// Create `${PLUGIN_DATA}` if it is missing. It is never emptied: not by
    /// a reload, an update or turning the plugin off.
    ///
    /// # Errors
    ///
    /// The folder cannot be created.
    pub fn ensure_data_dir(&self) -> std::io::Result<()> {
        secure_storage::ensure_private_dir(self.plugin_data())
    }
}

/// A plugin the loader refused whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejection {
    pub reason: String,
}

/// What discovery made of one folder.
#[derive(Debug, Clone)]
pub enum Discovered {
    Loaded(Box<Plugin>),
    /// Refused whole ([`Rung::Rejected`]).
    Rejected(Rejection),
    /// A project plugin whose name a global plugin has: it does nothing.
    Shadowed,
}

/// One folder under a plugin root.
#[derive(Debug, Clone)]
pub struct Found {
    /// The folder's name.
    pub name: String,
    pub dir: PathBuf,
    pub scope: Scope,
    pub discovered: Discovered,
}

impl Found {
    /// The loaded plugin, if it loaded.
    #[must_use]
    pub fn plugin(&self) -> Option<&Plugin> {
        match &self.discovered {
            Discovered::Loaded(plugin) => Some(plugin),
            _ => None,
        }
    }

    /// The key its switch is stored under: its folder, as a skill's is
    /// ([`crate::trust::switch_key`]).
    #[must_use]
    pub fn switch_key(&self) -> String {
        crate::trust::switch_key(&self.dir)
    }

    /// The key a project plugin's pin is stored under, `<workspace>:<name>`
    /// ([`crate::trust::trust_key`]); `None` for a global plugin.
    #[must_use]
    pub fn trust_key(&self) -> Option<String> {
        crate::trust::trust_key(self.scope, &self.dir, &self.name)
    }
}
