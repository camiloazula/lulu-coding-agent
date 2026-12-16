//! The memory capability: its type, its constructors, `impl Capability`, its request hook,
//! which re-surfaces the session's spills, and its session boundary.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{
    Capability, CapabilityContext, CapabilityKind, CapabilityResources, CapabilitySetting, Hooks,
    Instruction, Lifecycle, Provided, RequestEdit, RequestHooks, SessionMemory, WorkflowStep,
};
use model::Tool;

use crate::backend::file::WORKSPACE_ORPHAN_MIN_AGE;
use crate::backend::{BackendKind, MemoryHandle, Placement, CONFIG_BACKEND};
use crate::recall::recall_block;

/// The capability's registered name.
pub const CAPABILITY_NAME: &str = crate::ID;

static SETTINGS: [CapabilitySetting; 1] = [CapabilitySetting::text(
    CONFIG_BACKEND,
    "Storage backend",
    BackendKind::DEFAULT.as_str(),
    false,
)];

/// State shared by the capability, its tool, and every clone.
pub(crate) struct MemoryInner {
    pub(crate) handle: Arc<MemoryHandle>,
    workspace_dirs: RwLock<Arc<[PathBuf]>>,
    swept: AtomicBool,
}

impl MemoryInner {
    pub(crate) fn workspace_dirs_for(&self, ctx: &CapabilityContext) -> Arc<[PathBuf]> {
        if ctx.session.workspace_dirs.is_empty() {
            self.workspace_dirs.read().recover_poisoned().clone()
        } else {
            ctx.session.workspace_dirs.clone()
        }
    }
}

/// Session memory as a capability: it owns session identity, the transcript
/// store, and the workspace-local session layout, contributes them to the
/// bundle as the [`SessionMemory`] resource, and re-surfaces the session's
/// spills and task state on every request.
#[derive(Clone)]
pub struct MemoryCapability {
    inner: Arc<MemoryInner>,
}

impl Default for MemoryCapability {
    /// The file backend in the agent's storage: transcripts go to the
    /// sessions directory of the storage the agent binds (see
    /// `capabilities_core::CapabilityResources::storage`). Until it binds
    /// one, or when the agent has no storage, nothing is stored and every
    /// call that needs a transcript fails saying so.
    fn default() -> Self {
        Self::placed(BackendKind::File, Placement::Agent(None))
    }
}

impl MemoryCapability {
    /// The file backend with transcripts under `transcripts_dir`, whatever
    /// storage the agent has.
    #[must_use]
    pub fn with_file_backend(transcripts_dir: PathBuf) -> Self {
        Self::placed(BackendKind::File, Placement::Fixed(transcripts_dir))
    }

    /// The file backend with transcripts in `storage`'s sessions directory,
    /// whatever storage the agent has. Lulu's clients pass
    /// [`config::StorageDirs::lulu_home`].
    #[must_use]
    pub fn in_storage(storage: &config::StorageDirs) -> Self {
        Self::with_file_backend(storage.sessions())
    }

    /// The capability with Lulu's defaults, transcripts in
    /// `~/.lulu/sessions`, shared: the frontends keep it to reach the same
    /// handle the bundle exposes. [`crate::register`] gives it as a
    /// `dyn Capability`.
    #[must_use]
    pub fn shared_in_lulu_home() -> Arc<Self> {
        Arc::new(Self::in_storage(&config::StorageDirs::lulu_home()))
    }

    fn placed(kind: BackendKind, placement: Placement) -> Self {
        Self {
            inner: Arc::new(MemoryInner {
                handle: Arc::new(MemoryHandle::new(kind, placement)),
                workspace_dirs: RwLock::new(Arc::from([])),
                swept: AtomicBool::new(false),
            }),
        }
    }

    /// The session-memory handle frontends list, load, and delete through.
    /// It stays valid across backend switches and bundle rebuilds.
    #[must_use]
    pub fn session_memory(&self) -> Arc<dyn SessionMemory> {
        self.inner.handle.clone()
    }

    /// The selected backend.
    #[must_use]
    pub fn backend_kind(&self) -> BackendKind {
        self.inner.handle.kind()
    }

    #[cfg(test)]
    pub(crate) fn inner_workspace_dirs_for_test(&self, ctx: &CapabilityContext) -> Arc<[PathBuf]> {
        self.inner.workspace_dirs_for(ctx)
    }

    /// Ids reserved but not yet saved: writer locks held on ids nothing is
    /// saved under.
    #[must_use]
    pub fn unsaved_claims(&self) -> usize {
        self.inner.handle.backend().unsaved_claims()
    }
}

impl Capability for MemoryCapability {
    /// The one exception to "skip hidden files": a path under the folder this
    /// backend keeps session state in, when one of lulu's own notes (a
    /// truncated or elided output, the list of outputs saved to files) names it. The
    /// folder is read from the backend, so the text follows a relocated or
    /// replaced layout, and a backend with no such folder adds nothing.
    fn instructions(&self) -> Vec<Instruction> {
        let Some(dir) = self.inner.handle.sessions_dir() else {
            return Vec::new();
        };
        let dir = dir.to_string_lossy();
        let dir = dir.trim_end_matches('/');
        vec![Instruction::new(
            WorkflowStep::Inspect,
            format!(
                "Files under `{dir}/` are hidden, but `read` one when a note from lulu \
                 (a truncated or elided output, the list of outputs saved to files) names its path."
            ),
        )
        .last()]
    }

    fn name(&self) -> &'static str {
        crate::ID
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Mandatory
    }

    fn description(&self) -> &'static str {
        "Sessions, transcripts and recall"
    }

    fn group(&self) -> capabilities_core::CapabilityGroup {
        capabilities_core::CapabilityGroup::Context
    }

    fn settings(&self) -> &'static [CapabilitySetting] {
        &SETTINGS
    }

    fn configure(&self, cfg: &config::Config) {
        let configured = cfg.capability_config_str(
            CAPABILITY_NAME,
            CONFIG_BACKEND,
            BackendKind::DEFAULT.as_str(),
        );
        if let Some(kind) = BackendKind::parse(&configured) {
            self.inner.handle.select(kind);
        } else {
            tracing::warn!(
                capability = CAPABILITY_NAME,
                backend = %configured,
                kept = self.inner.handle.kind().as_str(),
                "unknown memory backend; keeping the current one"
            );
        }
    }

    fn bind_resources(&self, resources: &CapabilityResources) {
        *self.inner.workspace_dirs.write().recover_poisoned() = resources.workspace_dirs();
        self.inner.handle.follow(resources.storage());
    }

    fn provide(&self, out: &mut Provided) {
        out.provide::<dyn SessionMemory>(self.session_memory());
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        vec![crate::tools::history_lookup::history_lookup_tool(
            self.inner.clone(),
        )]
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            request: Some(self),
            lifecycle: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait]
impl RequestHooks for MemoryCapability {
    async fn before_request(&self, ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        let Some(layout) = self.inner.handle.layout(&ctx.session.id) else {
            return;
        };
        let workspace_dirs = self.inner.workspace_dirs_for(ctx);
        // How many spills recall lists is the plan's, like every share of the window.
        let entries = capabilities_core::budget::WindowPlan::compute(
            &ctx.model.limits,
            &ctx.model.engine_profile,
        )
        .recall_entries;
        let shown = crate::recall::Shown::of(&ctx.run.id, edit.messages);
        if let Some(block) = recall_block(&workspace_dirs, &layout, entries, &shown).await {
            edit.append_tail_context(&block);
        }
    }
}

#[async_trait]
impl Lifecycle for MemoryCapability {
    /// A session boundary. Which writer locks the memory keeps is the
    /// agent's to say, since only it knows which session it moves to
    /// ([`SessionMemory::let_go_sessions`]), so a boundary lets go of none.
    /// The first boundary starts a background sweep of old workspace session
    /// directories that have no transcript.
    async fn reset_session(&self, _source: capabilities_core::SessionSource) {
        let backend = self.inner.handle.backend();
        if !self.inner.swept.swap(true, Ordering::SeqCst) {
            let workspaces = self.inner.workspace_dirs.read().recover_poisoned().to_vec();
            if !workspaces.is_empty() {
                tokio::spawn(backend.sweep_orphans(workspaces, WORKSPACE_ORPHAN_MIN_AGE));
            }
        }
    }

    /// The agent ends: every writer lock it held is let go.
    async fn shutdown(&self, _reason: capabilities_core::SessionEndReason) {
        self.inner.handle.let_go_sessions(None);
    }
}
