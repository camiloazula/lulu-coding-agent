//! The workspace-context capability: its type, `impl Capability`, its request hook, which adds
//! the workspace's facts to the request, and its turn, gate and tool-result hooks, which keep a
//! change waiting until the guides above it have been read.

use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::budget::WindowPlan;
use capabilities_core::{
    Capability, CapabilityContext, CapabilitySetting, Hooks, Instruction, RequestEdit,
    RequestHooks, StatusRow, ToolGate, ToolGates, ToolResultHooks, TurnAbort, TurnFrozen,
    TurnHooks,
};
use config::Profile;
use serde_json::Value;

use crate::context::{discover_project_context, other_checkouts_line, render_context};
use crate::guard;
use crate::guides::{enabled_folders, Rules};
use crate::state::WorkspaceContextState;

/// The owner of the capability's slots in a session's state, and the slot of
/// the line naming the other checkouts in the working directory, which is
/// fixed for a turn ([`TurnFrozen`]).
const STATE_OWNER: &str = crate::ID;
const CHECKOUTS_KEY: &str = "other-checkouts";

/// The config key that turns the fallback to the other convention's guide
/// off (`capabilities.workspace-context.configurations.guide_fallback`).
pub(crate) const GUIDE_FALLBACK: &str = "guide_fallback";

const SETTINGS: [CapabilitySetting; 1] = [CapabilitySetting::boolean(
    GUIDE_FALLBACK,
    "Fall back to the other convention's guide (CLAUDE.md for AGENTS.md)",
    true,
)];

/// Whether `cfg` has the fallback to the other convention's guide on, as it is
/// unless the setting says off (`false`, `0`, `"no"`, `"off"`).
pub(crate) fn fallback_in(cfg: &config::Config) -> bool {
    !cfg.capability_config_value(crate::ID, GUIDE_FALLBACK)
        .is_some_and(config::switched_off)
}

/// The workspace-context capability.
#[derive(Clone, Default)]
pub struct WorkspaceContextCapability {
    pub(crate) state: Arc<WorkspaceContextState>,
}

impl Capability for WorkspaceContextCapability {
    fn name(&self) -> &'static str {
        crate::ID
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

    fn settings(&self) -> &'static [CapabilitySetting] {
        &SETTINGS
    }

    /// Read every profile's root guides once, so each session injects its own
    /// profile's on every request without touching the disk. Only the root of
    /// each folder is looked at: what is below one is found when a file there
    /// is changed.
    fn configure(&self, cfg: &config::Config) {
        let workspace_dirs = self.state.bound_workspace_dirs();
        let fallback = fallback_in(cfg);
        self.state.set_fallback(fallback);
        let scope = self.state.scope();
        let projects = Profile::ALL
            .into_iter()
            .map(|profile| {
                let project = discover_project_context(
                    &workspace_dirs,
                    scope,
                    Rules { profile, fallback },
                    cfg.from_project.project_instructions.as_deref(),
                );
                (profile, project)
            })
            .collect();
        self.state.set_projects(projects, cfg.profile());
    }

    /// The `guide` row of `/status`: the root guides named in the prompt.
    fn status_rows(&self, ctx: &CapabilityContext) -> Vec<StatusRow> {
        let project = self.state.project_for(ctx);
        let workspace_dirs = self.state.workspace_dirs_for(ctx);
        vec![StatusRow::new(
            "guide",
            crate::guides::guide_row(
                &project,
                &workspace_dirs,
                self.state.scope(),
                self.state.rules_for(ctx),
            ),
        )]
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            turn: Some(self),
            request: Some(self),
            gates: Some(self),
            results: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait]
impl TurnHooks for WorkspaceContextCapability {
    /// Rebuild the guides this session read from its journal, when the session
    /// was resumed in this process.
    async fn before_turn(&self, ctx: &CapabilityContext) -> Result<(), TurnAbort> {
        guard::rebuild(ctx).await;
        Ok(())
    }

    async fn after_turn(&self, ctx: &CapabilityContext) {
        TurnFrozen::thaw(ctx, STATE_OWNER, CHECKOUTS_KEY);
    }
}

#[async_trait]
impl RequestHooks for WorkspaceContextCapability {
    async fn before_request(&self, ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        let workspace_dirs = self.state.workspace_dirs_for(ctx);
        let project = self.state.project_for(ctx);
        let guide_bytes =
            WindowPlan::compute(&ctx.model.limits, &ctx.model.engine_profile).guide_bytes;
        // The checkouts below the working directory are looked for once a turn
        // (a few file reads, off the runtime) and the line stays as it was for
        // every request of it, so an engine that reuses the start of the last
        // request keeps it.
        let checkouts = if let Some(line) = TurnFrozen::frozen(ctx, STATE_OWNER, CHECKOUTS_KEY) {
            line
        } else {
            let made = other_checkouts_line(&workspace_dirs)
                .await
                .unwrap_or_default();
            TurnFrozen::text(ctx, STATE_OWNER, CHECKOUTS_KEY, || made)
        };
        let block = render_context(
            &workspace_dirs,
            &project,
            guide_bytes,
            &ctx.session.id,
            Some(&checkouts),
        )
        .await;
        edit.append_system_context(&block);
    }
}

#[async_trait]
impl ToolGates for WorkspaceContextCapability {
    /// Refuse a change until the model has `read` the root guide of the file's
    /// folder and the nearest guide above the file. A workspace with no guide
    /// is unaffected.
    async fn before_tool(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        _read_only: bool,
        args: &mut Value,
    ) -> ToolGate {
        let workspace_dirs = self.state.workspace_dirs_for(ctx);
        let project = self.state.project_for(ctx);
        guard::gate(
            ctx,
            name,
            args,
            &guard::Judging {
                rules: self.state.rules_for(ctx),
                scope: self.state.scope(),
                workspace_dirs: &workspace_dirs,
                roots: &project.guides,
            },
        )
    }
}

#[async_trait]
impl ToolResultHooks for WorkspaceContextCapability {
    async fn after_tool(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        args: &Value,
        result: &mut String,
    ) {
        if self.state.rules_for(ctx).is_off() {
            return;
        }
        let workspace_dirs = self.state.workspace_dirs_for(ctx);
        let Some(place) = guard::guide_read(name, args, result, &workspace_dirs) else {
            return;
        };
        // With the source folders' guides on, a guide read says which folder
        // it is for, so the model does not carry one folder's conventions to
        // another.
        let primary = enabled_folders(&workspace_dirs, config::GuideScope::Primary);
        let folder = place.parent().map(std::path::Path::to_path_buf);
        if let (Some(folder), config::GuideScope::All) = (folder, self.state.scope()) {
            if primary.first().is_none_or(|primary| primary.dir != folder) {
                let covered = enabled_folders(&workspace_dirs, config::GuideScope::All)
                    .iter()
                    .any(|root| folder.starts_with(&root.dir));
                if covered {
                    let spelled = crate::guides::spelled(&workspace_dirs[0], &folder);
                    *result = capabilities_core::with_note(
                        std::mem::take(result),
                        &format!(
                            "this guide is for the folder `{spelled}` and what is under it, not \
                             for the other folders of the project"
                        ),
                    );
                }
            }
        }
        guard::note_read(ctx, place);
    }
}
