use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::budget::WindowPlan;
use capabilities_core::{
    Capability, CapabilityContext, Instruction, RequestEdit, ToolGate, TurnFrozen,
};
use config::Profile;
use serde_json::Value;

use crate::context::{discover_project_context, other_checkouts_line, render_context};
use crate::guard;
use crate::state::WorkspaceContextState;

/// The owner of the capability's slots in a session's state, and the slot of
/// the line naming the other checkouts in the working directory, which is
/// fixed for a turn ([`TurnFrozen`]).
const STATE_OWNER: &str = "workspace-context";
const CHECKOUTS_KEY: &str = "other-checkouts";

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
        "Date, session, folder, branch, guides per request"
    }

    fn display_name(&self) -> &'static str {
        "workspace context"
    }

    fn group(&self) -> capabilities_core::CapabilityGroup {
        capabilities_core::CapabilityGroup::Context
    }

    /// Nothing static: the guide is named on the session's own `Project guide:`
    /// line in the workspace block, and that line (with its "read it before your
    /// first change") exists only in a session whose profile has a guide. The
    /// system prompt is composed once for every session, so a line here would
    /// still tell an `off` session to read a guide it was not given.
    fn instructions(&self) -> Vec<Instruction> {
        Vec::new()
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

    /// Refuse the session's first change until it has `read` the guide its
    /// profile names. A workspace with no guide is unaffected.
    async fn before_tool(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        _read_only: bool,
        _args: &mut Value,
    ) -> ToolGate {
        match self.state.guide_file_for(ctx) {
            Some(file) => {
                let workspace_dirs = self.state.workspace_dirs_for(ctx);
                guard::gate(ctx, name, &file, &workspace_dirs)
            }
            None => ToolGate::Proceed,
        }
    }

    async fn after_tool(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        args: &Value,
        result: &mut String,
    ) {
        if let Some(file) = self.state.guide_file_for(ctx) {
            let workspace_dirs = self.state.workspace_dirs_for(ctx);
            guard::note_tool(ctx, name, args, result, &workspace_dirs, &file);
        }
    }

    async fn before_request(&self, ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        let workspace_dirs = self.state.workspace_dirs_for(ctx);
        let project = self.state.project_for(ctx);
        let guide_bytes = WindowPlan::compute(&ctx.limits, &ctx.engine_profile).guide_bytes;
        // The checkouts below the working directory are looked for once a turn
        // (a few file reads, off the runtime) and the line stays as it was for
        // every request of it, so an engine that reuses the start of the last
        // request keeps it.
        let checkouts = match TurnFrozen::frozen(ctx, STATE_OWNER, CHECKOUTS_KEY) {
            Some(line) => line,
            None => {
                let made = other_checkouts_line(&workspace_dirs)
                    .await
                    .unwrap_or_default();
                TurnFrozen::text(ctx, STATE_OWNER, CHECKOUTS_KEY, || made)
            }
        };
        let block = render_context(
            &workspace_dirs,
            &project,
            guide_bytes,
            &ctx.session_id,
            Some(&checkouts),
        )
        .await;
        edit.append_system_context(&block);
    }

    async fn after_turn(&self, ctx: &CapabilityContext) {
        TurnFrozen::thaw(ctx, STATE_OWNER, CHECKOUTS_KEY);
    }
}
