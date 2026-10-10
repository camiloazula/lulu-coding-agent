use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::budget::WindowPlan;
use capabilities_core::{Capability, CapabilityContext, Instruction, RequestEdit, WorkflowStep};
use config::Profile;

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
        "Date, folder, branch and guides in each request"
    }

    fn display_name(&self) -> &'static str {
        "workspace context"
    }

    fn group(&self) -> capabilities_core::CapabilityGroup {
        capabilities_core::CapabilityGroup::Context
    }

    /// The guide is named, not injected, so the model is told when to read it:
    /// before it changes anything. Nothing is said in a workspace with no
    /// guide, where the line under Workspace context is not there either.
    fn instructions(&self) -> Vec<Instruction> {
        if !self.state.has_a_guide() {
            return Vec::new();
        }
        vec![Instruction::new(
            WorkflowStep::Modify,
            "Before your first change, `read` the project guide named under Workspace context.",
        )
        .first()]
    }

    fn bind_resources(&self, resources: &capabilities_core::CapabilityResources) {
        self.state.bind_resources(resources);
    }

    /// Read every profile's guides once, so each session injects its own
    /// profile's on every request without touching the disk.
    fn configure(&self, cfg: &config::Config) {
        let workspace_dirs = self.state.bound_workspace_dirs();
        let projects = Profile::ALL
            .into_iter()
            .map(|profile| {
                let project = discover_project_context(
                    &workspace_dirs,
                    profile,
                    cfg.project_instructions.as_deref(),
                );
                (profile, project)
            })
            .collect();
        self.state.set_projects(projects, cfg.profile());
    }

    async fn before_request(&self, ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        let workspace_dirs = self.state.workspace_dirs_for(ctx);
        let project = self.state.project_for(ctx);
        let guide_bytes = WindowPlan::compute(&ctx.limits, &ctx.engine_profile).guide_bytes;
        let block = render_context(&workspace_dirs, &project, guide_bytes).await;
        edit.append_system_context(&block);
    }
}
