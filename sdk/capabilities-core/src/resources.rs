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
    handles: Handles,
}

impl Provided {
    /// Offer `handle` as the resource `R`. A second offer of `R` replaces the
    /// first: the later handle is kept.
    pub fn provide<R: Resource + ?Sized>(&mut self, handle: R::Handle) {
        self.handles.insert::<R>(handle);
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
        self.handles.remove::<R>()
    }

    /// The names of the resources offered, in the order first offered.
    pub fn names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.handles.entries.iter().map(|entry| entry.name)
    }
}

/// Handles by resource, at most one per resource, in the order first put in.
#[derive(Clone, Default)]
struct Handles {
    entries: Vec<Offer>,
}

/// One resource's handle in [`Handles`]: which resource, under what name.
#[derive(Clone)]
struct Offer {
    resource: TypeId,
    name: &'static str,
    handle: Arc<dyn Any + Send + Sync>,
}

impl Handles {
    /// Put in `handle` as `R`'s, in place of the one there.
    fn insert<R: Resource + ?Sized>(&mut self, handle: R::Handle) {
        let entry = Offer {
            resource: TypeId::of::<R>(),
            name: R::NAME,
            handle: Arc::new(handle),
        };
        self.put(entry);
    }

    /// Put in `entry`, in place of the one there for its resource.
    fn put(&mut self, entry: Offer) {
        match self
            .entries
            .iter_mut()
            .find(|there| there.resource == entry.resource)
        {
            Some(there) => *there = entry,
            None => self.entries.push(entry),
        }
    }

    fn position<R: Resource + ?Sized>(&self) -> Option<usize> {
        let resource = TypeId::of::<R>();
        self.entries
            .iter()
            .position(|entry| entry.resource == resource)
    }

    /// `R`'s handle, when one is here.
    fn get<R: Resource + ?Sized>(&self) -> Option<R::Handle> {
        let entry = &self.entries[self.position::<R>()?];
        entry.handle.downcast_ref::<R::Handle>().cloned()
    }

    /// `R`'s handle, taken out.
    fn remove<R: Resource + ?Sized>(&mut self) -> Option<R::Handle> {
        let handle = self.get::<R>();
        self.entries.remove(self.position::<R>()?);
        handle
    }
}

/// What a bundle hands every capability at bind
/// ([`Capability::bind_resources`]): the folders, storage, credentials and
/// guide scope the agent sets, and the handle of every [`Resource`] a loaded
/// capability offers.
#[derive(Clone, Default)]
pub struct CapabilityResources {
    workspace_dirs: Arc<[PathBuf]>,
    storage: Option<config::StorageDirs>,
    credentials: Option<Arc<dyn config::credentials::CredentialStore>>,
    guide_scope: config::GuideScope,
    offered: Handles,
}

impl CapabilityResources {
    #[must_use]
    pub fn new(code_intelligence: Option<Arc<dyn CodeIntelligence>>) -> Self {
        Self {
            workspace_dirs: Arc::from([]),
            storage: None,
            credentials: None,
            guide_scope: config::GuideScope::Primary,
            offered: Handles::default(),
        }
        .with::<dyn CodeIntelligence>(code_intelligence)
    }

    /// `R`'s handle, `handle`, in place of the one here; `None` leaves none.
    #[must_use]
    pub fn with<R: Resource + ?Sized>(mut self, handle: Option<R::Handle>) -> Self {
        match handle {
            Some(handle) => self.offered.insert::<R>(handle),
            None => {
                self.offered.remove::<R>();
            }
        }
        self
    }

    /// Every resource `provided` holds, but one already here: of two
    /// capabilities that offer a resource, the first one's handle is kept.
    #[must_use]
    pub fn with_offered(mut self, provided: Provided) -> Self {
        for entry in provided.handles.entries {
            if !self
                .offered
                .entries
                .iter()
                .any(|there| there.resource == entry.resource)
            {
                self.offered.put(entry);
            }
        }
        self
    }

    /// The handle of the resource `R`, when a capability offered one. The
    /// agent sets [`WorkspaceDirs`]' itself ([`Self::with_workspace_dirs`]):
    /// the owner's folders, else the process's folder.
    #[must_use]
    pub fn get<R: Resource + ?Sized>(&self) -> Option<R::Handle> {
        self.offered.get::<R>()
    }

    /// The workspace folders, read by [`Self::workspace_dirs`] and as the
    /// [`WorkspaceDirs`] resource.
    #[must_use]
    pub fn with_workspace_dirs(mut self, workspace_dirs: Vec<PathBuf>) -> Self {
        self.offered.insert::<WorkspaceDirs>(workspace_dirs.clone());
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
    pub fn with_session_memory(self, session_memory: Option<Arc<dyn SessionMemory>>) -> Self {
        self.with::<dyn SessionMemory>(session_memory)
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
    pub fn with_plugin_skill_roots(self, roots: Option<Arc<dyn PluginSkillRoots>>) -> Self {
        self.with::<dyn PluginSkillRoots>(roots)
    }

    /// The plugin MCP servers the plugins capability contributes, when it is
    /// loaded ([`PluginMcpServers`] is a [`Resource`]).
    #[must_use]
    pub fn with_plugin_mcp_servers(self, servers: Option<Arc<dyn PluginMcpServers>>) -> Self {
        self.with::<dyn PluginMcpServers>(servers)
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
        self.get::<dyn CodeIntelligence>()
    }

    #[must_use]
    pub fn workspace_dirs(&self) -> Arc<[PathBuf]> {
        self.workspace_dirs.clone()
    }

    #[must_use]
    pub fn session_memory(&self) -> Option<Arc<dyn SessionMemory>> {
        self.get::<dyn SessionMemory>()
    }

    /// Where a plugin's skills are, when the plugins capability is loaded.
    #[must_use]
    pub fn plugin_skill_roots(&self) -> Option<Arc<dyn PluginSkillRoots>> {
        self.get::<dyn PluginSkillRoots>()
    }

    /// The MCP servers plugins add, when the plugins capability is loaded.
    #[must_use]
    pub fn plugin_mcp_servers(&self) -> Option<Arc<dyn PluginMcpServers>> {
        self.get::<dyn PluginMcpServers>()
    }

    /// The agent's storage directories (see [`Self::with_storage`]).
    #[must_use]
    pub fn storage(&self) -> Option<&config::StorageDirs> {
        self.storage.as_ref()
    }
}
