//! The off profile: no guide is named, no write is held, and leaving it brings the guide back.

use capabilities_core::{
    profile_setting, Capability, CapabilityContext, ToolGate, ToolGates, ToolResultHooks,
};
use serde_json::json;

use super::TEST_GUIDE_FILE;
use crate::WorkspaceContextCapability;

const OK: &str = r#"{"code":"ok","data":{}}"#;

async fn read(
    capability: &WorkspaceContextCapability,
    ctx: &CapabilityContext,
    path: &str,
    result: &str,
) {
    capability
        .after_tool(
            ctx,
            "read",
            &json!({ "path": path }),
            &mut result.to_string(),
        )
        .await;
}

fn unknown_window_bytes() -> usize {
    super::unknown_window_bytes()
}

/// A workspace with a guide, the capability configured with `profile` as
/// the default, and a session that chooses `choice` (if any).
fn with_profile(
    profile: config::Profile,
    choice: Option<&str>,
) -> (
    tempfile::TempDir,
    WorkspaceContextCapability,
    CapabilityContext,
) {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(dir.path().join(TEST_GUIDE_FILE), "guide-body-marker").unwrap();
    std::fs::write(dir.path().join("CLAUDE.md"), "guide-body-marker").unwrap();
    let capability = WorkspaceContextCapability::default();
    capability.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![dir.path().to_path_buf()]),
    );
    let mut cfg = config::Config::default();
    cfg.set_profile(profile);
    capability.configure(&cfg);
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = std::sync::Arc::from([dir.path().to_path_buf()]);
    if let Some(choice) = choice {
        profile_setting(profile).set(&ctx.session.state, choice);
    }
    (dir, capability, ctx)
}

#[tokio::test]
async fn off_names_no_guide_and_holds_no_write() {
    let (_dir, capability, ctx) = with_profile(config::Profile::Off, None);
    let block = capability.state.project_for(&ctx);
    assert!(block.guides.is_empty(), "no guide is discovered under off");
    let gate = capability
        .before_tool(&ctx, "write", false, &mut json!({ "path": "x.txt" }))
        .await;
    assert!(matches!(gate, ToolGate::Proceed), "{gate:?}");
}

#[tokio::test]
async fn a_session_that_chooses_off_drops_the_guide_of_the_default() {
    let (_dir, capability, ctx) = with_profile(config::Profile::Agents, Some("off"));
    assert!(capability.state.project_for(&ctx).guides.is_empty());
    let gate = capability
        .before_tool(&ctx, "edit", false, &mut json!({ "path": "x.txt" }))
        .await;
    assert!(matches!(gate, ToolGate::Proceed), "{gate:?}");
}

#[tokio::test]
async fn a_read_made_before_off_still_counts_when_the_session_returns() {
    let (_dir, capability, ctx) = with_profile(config::Profile::Claude, Some("claude"));
    read(&capability, &ctx, "CLAUDE.md", OK).await;
    profile_setting(config::Profile::Claude).set(&ctx.session.state, "off");
    profile_setting(config::Profile::Claude).set(&ctx.session.state, "claude");
    let gate = capability
        .before_tool(&ctx, "write", false, &mut json!({ "path": "x.txt" }))
        .await;
    assert!(matches!(gate, ToolGate::Proceed), "{gate:?}");
}

#[tokio::test]
async fn a_read_made_while_off_does_not_count_once_the_session_returns() {
    let (_dir, capability, ctx) = with_profile(config::Profile::Claude, Some("off"));
    read(&capability, &ctx, "CLAUDE.md", OK).await;
    profile_setting(config::Profile::Claude).set(&ctx.session.state, "claude");
    let gate = capability
        .before_tool(&ctx, "write", false, &mut json!({ "path": "x.txt" }))
        .await;
    assert!(matches!(gate, ToolGate::Deny { .. }), "{gate:?}");
}

#[tokio::test]
async fn the_project_instructions_still_render_under_off() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(dir.path().join(TEST_GUIDE_FILE), "guide-body-marker").unwrap();
    let capability = WorkspaceContextCapability::default();
    capability.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![dir.path().to_path_buf()]),
    );
    let mut cfg = config::Config::default();
    cfg.set_profile(config::Profile::Off);
    cfg.from_project.project_instructions = Some("house-rule-marker: run the gates.".to_string());
    capability.configure(&cfg);
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = std::sync::Arc::from([dir.path().to_path_buf()]);
    let project = capability.state.project_for(&ctx);
    let block = crate::context::render_context(
        &[dir.path().to_path_buf()],
        &project,
        unknown_window_bytes(),
        "",
        None,
    )
    .await;
    assert!(block.contains("house-rule-marker"), "{block}");
    assert!(!block.contains("Project guide"), "{block}");
}

#[tokio::test]
async fn a_session_that_leaves_off_gets_its_guide_back() {
    let (_dir, capability, ctx) = with_profile(config::Profile::Off, Some("agents"));
    let gate = capability
        .before_tool(&ctx, "write", false, &mut json!({ "path": "x.txt" }))
        .await;
    assert!(matches!(gate, ToolGate::Deny { .. }), "{gate:?}");
}
