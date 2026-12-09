use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, PoisonError, RwLock};

use capabilities_core::{CapabilityContext, CapabilityResources};
use config::{GuideScope, Profile};

use crate::guides::{RootGuide, Rules};

/// A text of the workspace named by its file: the project config's
/// `instructions`, which are injected framed as untrusted.
#[derive(Debug, Clone)]
pub(crate) struct ProjectGuide {
    pub(crate) file: String,
    pub(crate) body: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ProjectContext {
    /// The root guide of each folder whose guides count, the primary's first
    /// (`GuideScope`): the files the prompt names and the guard requires.
    pub(crate) guides: Vec<RootGuide>,
    /// The name the prompt gives a subfolder's guide, when the profile has
    /// guides at all (`off` has none). Fixed by the profile: the block never
    /// depends on what is below a root.
    pub(crate) subfolder_name: Option<&'static str>,
    /// What the project's `.lulu/config.yaml` adds as `instructions`
    /// (`Config::project_instructions`), kept with the guides because it is the
    /// same kind of text: workspace content, framed as untrusted.
    pub(crate) instructions: Option<ProjectGuide>,
}

/// Resources and discovered project context owned by one capability instance.
#[derive(Default)]
pub(crate) struct WorkspaceContextState {
    workspace_dirs: RwLock<Arc<[PathBuf]>>,
    /// Every profile's project context: each session reads its own profile's.
    projects: RwLock<HashMap<Profile, ProjectContext>>,
    /// The configured profile, for a session that chose none.
    default_profile: RwLock<Profile>,
    /// Whose guides count (`guides:` of the project), from the agent.
    scope: RwLock<GuideScope>,
    /// Whether a folder with no guide of the profile's convention names the
    /// other's (`guide_fallback`); `None` before the config was read, which
    /// is on.
    fallback: RwLock<Option<bool>>,
}

impl WorkspaceContextState {
    pub(crate) fn bind_resources(&self, resources: &CapabilityResources) {
        *self
            .workspace_dirs
            .write()
            .unwrap_or_else(PoisonError::into_inner) = resources.workspace_dirs();
        *self.scope.write().unwrap_or_else(PoisonError::into_inner) = resources.guide_scope();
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

    pub(crate) fn scope(&self) -> GuideScope {
        *self.scope.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keep `fallback` (the config's `guide_fallback`).
    pub(crate) fn set_fallback(&self, fallback: bool) {
        *self
            .fallback
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(fallback);
    }

    /// Whether the other convention's guide is the fallback: on unless the
    /// config turned it off.
    pub(crate) fn fallback(&self) -> bool {
        self.fallback
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .unwrap_or(true)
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

    /// The profile of the session in `ctx`: its own choice, or the default.
    pub(crate) fn profile_for(&self, ctx: &CapabilityContext) -> Profile {
        let default = *self
            .default_profile
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        ctx.session_state.profile(default)
    }

    /// How the guides of the session in `ctx` are looked for.
    pub(crate) fn rules_for(&self, ctx: &CapabilityContext) -> Rules {
        Rules {
            profile: self.profile_for(ctx),
            fallback: self.fallback(),
        }
    }

    /// The project context of the session in `ctx`: its profile's guides.
    pub(crate) fn project_for(&self, ctx: &CapabilityContext) -> ProjectContext {
        self.project(self.profile_for(ctx))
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
