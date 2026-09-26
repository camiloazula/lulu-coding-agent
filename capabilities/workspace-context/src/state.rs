use std::path::PathBuf;
use std::sync::{Arc, PoisonError, RwLock};

use capabilities_core::{CapabilityContext, CapabilityResources, CodeIntelligence};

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
}

/// Resources and discovered project context owned by one capability instance.
#[derive(Default)]
pub(crate) struct WorkspaceContextState {
    code_intelligence: RwLock<Option<Arc<dyn CodeIntelligence>>>,
    workspace_dirs: RwLock<Arc<[PathBuf]>>,
    project: RwLock<ProjectContext>,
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

    pub(crate) fn set_project(&self, project: ProjectContext) {
        *self.project.write().unwrap_or_else(PoisonError::into_inner) = project;
    }

    pub(crate) fn project(&self) -> ProjectContext {
        self.project
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}
