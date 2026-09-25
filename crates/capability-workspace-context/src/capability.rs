use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::budget::BudgetLadder;
use capabilities_core::{Capability, CapabilityContext, RequestEdit};

use crate::context::{discover_project_context, render_context};
use crate::state::WorkspaceContextState;

/// The workspace-context capability.
#[derive(Clone, Default)]
pub struct WorkspaceContextCapability {
    pub(crate) state: Arc<WorkspaceContextState>,
}

#[async_trait]
impl Capability for WorkspaceContextCapability {
    fn name(&self) -> &'static str {
        "workspace-context"
    }

    fn description(&self) -> &'static str {
        "Workspace context injection."
    }

    fn bind_resources(&self, resources: &capabilities_core::CapabilityResources) {
        self.state.bind_resources(resources);
    }

    fn configure(&self, cfg: &config::Config) {
        let code_intelligence = self.state.code_intelligence();
        let workspace_dirs = self.state.bound_workspace_dirs();
        let project = discover_project_context(
            &workspace_dirs,
            code_intelligence,
            capability_profile::profile_from_config(cfg),
        );
        self.state.set_project(project);
    }

    async fn before_request(&self, ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        let workspace_dirs = self.state.workspace_dirs_for(ctx);
        let project = self.state.project();
        let guide_bytes = BudgetLadder::new(ctx.context_window).guide_bytes();
        let block = render_context(&workspace_dirs, &project, guide_bytes).await;
        edit.append_tail_context(&block);
    }
}
