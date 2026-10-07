use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, PoisonError, RwLock};

use capabilities_core::{CapabilityContext, CapabilityResources, CodeIntelligence};
use config::Profile;

#[derive(Debug, Clone)]
pub(crate) struct ProjectGuide {
    pub(crate) file: String,
    pub(crate) body: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ProjectContext {
    pub(crate) summary: Option<String>,
    pub(crate) guide: Option<ProjectGuide>,
    /// The workspace-root markdown file a short pointer guide names, followed
    /// one hop. `None` when the guide is long or names nothing readable.
    pub(crate) linked: Option<ProjectGuide>,
    /// What the project's `.lulu/config.yaml` adds as `instructions`
    /// (`Config::project_instructions`), kept with the guides because it is the
    /// same kind of text: workspace content, framed as untrusted.
    pub(crate) instructions: Option<ProjectGuide>,
}

/// Resources and discovered project context owned by one capability instance.
#[derive(Default)]
pub(crate) struct WorkspaceContextState {
    code_intelligence: RwLock<Option<Arc<dyn CodeIntelligence>>>,
    workspace_dirs: RwLock<Arc<[PathBuf]>>,
    /// Every profile's project context: each session reads its own profile's.
    projects: RwLock<HashMap<Profile, ProjectContext>>,
    /// The configured profile, for a session that chose none.
    default_profile: RwLock<Profile>,
}

impl WorkspaceContextState {
    pub(crate) fn bind_resources(&self, resources: &CapabilityResources) {
        *self
            .code_intelligence
            .write()
            .unwrap_or_else(PoisonError::into_inner) = resources.code_intelligence();
        *self
            .workspace_dirs
            .write()
            .unwrap_or_else(PoisonError::into_inner) = resources.workspace_dirs();
    }

    pub(crate) fn code_intelligence(&self) -> Option<Arc<dyn CodeIntelligence>> {
        self.code_intelligence
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn bound_workspace_dirs(&self) -> Arc<[PathBuf]> {
        self.workspace_dirs
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn workspace_dirs_for(&self, ctx: &CapabilityContext) -> Arc<[PathBuf]> {
        if ctx.workspace_dirs.is_empty() {
            self.bound_workspace_dirs()
        } else {
            ctx.workspace_dirs.clone()
        }
    }

    /// Keep every profile's `projects`, and `default_profile` for a session
    /// that chose none.
    pub(crate) fn set_projects(
        &self,
        projects: HashMap<Profile, ProjectContext>,
        default_profile: Profile,
    ) {
        *self
            .projects
            .write()
            .unwrap_or_else(PoisonError::into_inner) = projects;
        *self
            .default_profile
            .write()
            .unwrap_or_else(PoisonError::into_inner) = default_profile;
    }

    /// The project context of the session in `ctx`: its profile's guides.
    pub(crate) fn project_for(&self, ctx: &CapabilityContext) -> ProjectContext {
        let default = *self
            .default_profile
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        self.project(ctx.session_state.profile(default))
    }

    pub(crate) fn project(&self, profile: Profile) -> ProjectContext {
        self.projects
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&profile)
            .cloned()
            .unwrap_or_default()
    }
}
