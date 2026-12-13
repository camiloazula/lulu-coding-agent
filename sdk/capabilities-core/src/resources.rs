//! The resources capabilities share: what one capability offers the others
//! ([`Resource`], [`Provided`]), and what a bundle hands every capability at
//! bind ([`CapabilityResources`]).

use std::any::{Any, TypeId};
use std::path::PathBuf;
use std::sync::Arc;

use crate::{
    Capability, CodeIntelligence, HistoryMaintainer, PluginMcpServers, PluginSkillRoots,
    SessionMemory, Shell, ToolClaims, WorkingSet,
};

/// Something one capability offers the others, through
/// [`Capability::provide`]: at most one loaded capability of a bundle offers
/// it, and bundle assembly refuses a second. A handle is a clone of state the
/// capability fixed when it was built, so reading it once per build or once
/// per use returns the same thing; a capability's constructor stays free of
/// side effects because discovery also builds capabilities for listings and
/// rebuild candidates.
pub trait Resource: 'static {
    /// The name a collision is reported under.
    const NAME: &'static str;
    /// What is handed around.
    type Handle: Clone + Send + Sync + 'static;
}

/// The workspace roots a capability anchors, when it is the active
/// sandbox-style backend. Bundle assembly injects the sole value into
/// [`CapabilityResources`] and every context; with no owner, the process's
/// folder stands in.
pub struct WorkspaceDirs;

impl Resource for WorkspaceDirs {
    const NAME: &'static str = "workspace_dirs";
    type Handle = Vec<PathBuf>;
}

/// The code-intelligence service of the active I/O backend: peers reach it
/// through [`Capability::bind_resources`] instead of depending on that
/// backend's crate.
impl Resource for dyn CodeIntelligence {
    const NAME: &'static str = "code_intelligence";
    type Handle = Arc<dyn CodeIntelligence>;
}

/// The maintainer that rewrites the durable conversation in the
/// session-memory store when it grows too long. The agent triggers the sole
/// one at safe lifecycle points (manual `/compact`, and after a settled
/// turn); all compaction policy (the auto-threshold, result acceptance,
/// failure wording, and no-op behavior) and the store's read-modify-write
/// live in the maintainer, not the agent.
impl Resource for dyn HistoryMaintainer {
    const NAME: &'static str = "history_maintainer";
    type Handle = Arc<dyn HistoryMaintainer>;
}

/// The skill roots the plugins add, offered by the plugins capability: the
/// skills capability reads them through [`CapabilityResources`] so neither
/// crate depends on the other.
impl Resource for dyn PluginSkillRoots {
    const NAME: &'static str = "plugin_skill_roots";
    type Handle = Arc<dyn PluginSkillRoots>;
}

/// The MCP servers the plugins add, offered by the plugins capability: the
/// MCP capability reads them through [`CapabilityResources`] so neither
/// crate depends on the other.
impl Resource for dyn PluginMcpServers {
    const NAME: &'static str = "plugin_mcp_servers";
    type Handle = Arc<dyn PluginMcpServers>;
}

/// Session memory: session identity, the transcript store, and the on-disk
/// session layout, offered by the memory capability. Peers reach it through
/// [`CapabilityResources`] or [`SessionScope::memory`](crate::SessionScope::memory).
impl Resource for dyn SessionMemory {
    const NAME: &'static str = "session_memory";
    type Handle = Arc<dyn SessionMemory>;
}

/// The record of the files this session's tools wrote, offered by the active
/// I/O backend. A frontend asks it what changed and to revert a file.
impl Resource for dyn WorkingSet {
    const NAME: &'static str = "working_set";
    type Handle = Arc<dyn WorkingSet>;
}

/// The shell the active I/O backend runs commands in. A frontend runs one
/// command in it (the SDK asks the permission gate first, as for a `bash`
/// call).
impl Resource for dyn Shell {
    const NAME: &'static str = "shell";
    type Handle = Arc<dyn Shell>;
}

/// The plugins' claims on the canonical tool names, offered by the plugins
/// capability: bundle assembly withholds any tool of a canonical name no
/// plugin owns, and `/websearch` lists and switches the claimants, without
/// either depending on that crate.
impl Resource for dyn ToolClaims {
    const NAME: &'static str = "tool_claims";
    type Handle = Arc<dyn ToolClaims>;
}

/// What one capability offered its peers ([`Capability::provide`]), by
/// resource, in the order first offered.
#[derive(Default)]
pub struct Provided {
    offers: Vec<Offer>,
}

/// One resource [`Provided`] holds: which, under what name, and its handle.
struct Offer {
    resource: TypeId,
    name: &'static str,
    handle: Box<dyn Any + Send + Sync>,
}

impl Provided {
    /// Offer `handle` as the resource `R`. A second offer of `R` replaces the
    /// first: the later handle is kept.
    pub fn provide<R: Resource + ?Sized>(&mut self, handle: R::Handle) {
        let resource = TypeId::of::<R>();
        let handle: Box<dyn Any + Send + Sync> = Box::new(handle);
        if let Some(offer) = self
            .offers
            .iter_mut()
            .find(|offer| offer.resource == resource)
        {
            offer.handle = handle;
        } else {
            self.offers.push(Offer {
                resource,
                name: R::NAME,
                handle,
            });
        }
    }

    /// What `capability` offers ([`Capability::provide`]).
    #[must_use]
    pub fn of(capability: &dyn Capability) -> Self {
        let mut provided = Self::default();
        capability.provide(&mut provided);
        provided
    }

    /// The handle of `R` offered by the first of `capabilities` that offers
    /// one.
    pub fn first<'a, R: Resource + ?Sized>(
        capabilities: impl IntoIterator<Item = &'a Arc<dyn Capability>>,
    ) -> Option<R::Handle> {
        capabilities
            .into_iter()
            .find_map(|capability| Self::of(capability.as_ref()).take::<R>())
    }

    /// The handle of `R`, taken out, when it was offered.
    pub fn take<R: Resource + ?Sized>(&mut self) -> Option<R::Handle> {
        let resource = TypeId::of::<R>();
        let at = self
            .offers
            .iter()
            .position(|offer| offer.resource == resource)?;
        self.offers
            .remove(at)
            .handle
            .downcast::<R::Handle>()
            .ok()
            .map(|handle| *handle)
    }

    /// The names of the resources offered, in the order first offered.
    pub fn names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.offers.iter().map(|offer| offer.name)
    }
}

/// Typed resources contributed by loaded capabilities and injected into their
/// peers during bundle assembly.
#[derive(Clone, Default)]
pub struct CapabilityResources {
    code_intelligence: Option<Arc<dyn CodeIntelligence>>,
    workspace_dirs: Arc<[PathBuf]>,
    session_memory: Option<Arc<dyn SessionMemory>>,
    storage: Option<config::StorageDirs>,
    plugin_skill_roots: Option<Arc<dyn PluginSkillRoots>>,
    plugin_mcp_servers: Option<Arc<dyn PluginMcpServers>>,
    credentials: Option<Arc<dyn config::credentials::CredentialStore>>,
    guide_scope: config::GuideScope,
}

impl CapabilityResources {
    #[must_use]
    pub fn new(code_intelligence: Option<Arc<dyn CodeIntelligence>>) -> Self {
        Self {
            code_intelligence,
            workspace_dirs: Arc::from([]),
            session_memory: None,
            storage: None,
            plugin_skill_roots: None,
            plugin_mcp_servers: None,
            credentials: None,
            guide_scope: config::GuideScope::Primary,
        }
    }

    #[must_use]
    pub fn with_workspace_dirs(mut self, workspace_dirs: Vec<PathBuf>) -> Self {
        self.workspace_dirs = Arc::from(workspace_dirs);
        self
    }

    /// Whose guide files the session names and requires read: the project's
    /// `guides:` setting (`docs/design/projects.md`), which only the agent
    /// knows how to find. The primary's alone unless said.
    #[must_use]
    pub fn with_guide_scope(mut self, guide_scope: config::GuideScope) -> Self {
        self.guide_scope = guide_scope;
        self
    }

    /// The scope of the guide files (see [`Self::with_guide_scope`]).
    #[must_use]
    pub fn guide_scope(&self) -> config::GuideScope {
        self.guide_scope
    }

    #[must_use]
    pub fn with_session_memory(mut self, session_memory: Option<Arc<dyn SessionMemory>>) -> Self {
        self.session_memory = session_memory;
        self
    }

    /// Where the agent stores what it keeps outside the workspace, or `None`
    /// when it was given no storage and keeps nothing there.
    #[must_use]
    pub fn with_storage(mut self, storage: Option<config::StorageDirs>) -> Self {
        self.storage = storage;
        self
    }

    /// The plugin skill roots the plugins capability contributes, when it is
    /// loaded ([`PluginSkillRoots`] is a [`Resource`]).
    #[must_use]
    pub fn with_plugin_skill_roots(mut self, roots: Option<Arc<dyn PluginSkillRoots>>) -> Self {
        self.plugin_skill_roots = roots;
        self
    }

    /// The plugin MCP servers the plugins capability contributes, when it is
    /// loaded ([`PluginMcpServers`] is a [`Resource`]).
    #[must_use]
    pub fn with_plugin_mcp_servers(mut self, servers: Option<Arc<dyn PluginMcpServers>>) -> Self {
        self.plugin_mcp_servers = servers;
        self
    }

    /// The store secrets are kept in (the OS keyring for lulu), when the
    /// client gave the agent one: where the MCP capability reads the secret a
    /// server is owed as it spawns. The client picks it, as it picks where
    /// provider keys are fetched from.
    #[must_use]
    pub fn with_credentials(
        mut self,
        credentials: Option<Arc<dyn config::credentials::CredentialStore>>,
    ) -> Self {
        self.credentials = credentials;
        self
    }

    /// The credential store (see [`Self::with_credentials`]).
    #[must_use]
    pub fn credentials(&self) -> Option<Arc<dyn config::credentials::CredentialStore>> {
        self.credentials.clone()
    }

    #[must_use]
    pub fn code_intelligence(&self) -> Option<Arc<dyn CodeIntelligence>> {
        self.code_intelligence.clone()
    }

    #[must_use]
    pub fn workspace_dirs(&self) -> Arc<[PathBuf]> {
        self.workspace_dirs.clone()
    }

    #[must_use]
    pub fn session_memory(&self) -> Option<Arc<dyn SessionMemory>> {
        self.session_memory.clone()
    }

    /// Where a plugin's skills are, when the plugins capability is loaded.
    #[must_use]
    pub fn plugin_skill_roots(&self) -> Option<Arc<dyn PluginSkillRoots>> {
        self.plugin_skill_roots.clone()
    }

    /// The MCP servers plugins add, when the plugins capability is loaded.
    #[must_use]
    pub fn plugin_mcp_servers(&self) -> Option<Arc<dyn PluginMcpServers>> {
        self.plugin_mcp_servers.clone()
    }

    /// The agent's storage directories (see [`Self::with_storage`]).
    #[must_use]
    pub fn storage(&self) -> Option<&config::StorageDirs> {
        self.storage.as_ref()
    }
}
