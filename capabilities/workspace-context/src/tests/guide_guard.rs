//! The guard that refuses a session's first write or edit until it has read the guide.

use capabilities_core::{Capability, CapabilityContext, ToolGate, ToolGates, ToolResultHooks};
use serde_json::{json, Value};

use super::TEST_GUIDE_FILE;
use crate::WorkspaceContextCapability;

const GUIDE_BODY: &str = "guide-body-marker: run the gates first.";

/// The capability configured over a workspace that holds the default
/// profile's guide (or none), and a detached session context rooted in it.
fn guarded(
    with_guide: bool,
) -> (
    tempfile::TempDir,
    WorkspaceContextCapability,
    CapabilityContext,
) {
    let dir = tempfile::TempDir::new().unwrap();
    if with_guide {
        std::fs::write(dir.path().join(TEST_GUIDE_FILE), GUIDE_BODY).unwrap();
    }
    let capability = WorkspaceContextCapability::default();
    capability.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![dir.path().to_path_buf()]),
    );
    capability.configure(&config::Config::default());
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = std::sync::Arc::from([dir.path().to_path_buf()]);
    (dir, capability, ctx)
}

async fn gate(
    capability: &WorkspaceContextCapability,
    ctx: &CapabilityContext,
    tool: &str,
) -> ToolGate {
    capability
        .before_tool(ctx, tool, false, &mut json!({ "path": "src/lib.rs" }))
        .await
}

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

const OK: &str = r#"{"code":"ok","data":{}}"#;

#[tokio::test]
async fn the_first_write_or_edit_is_refused_until_the_guide_is_read() {
    let (_dir, capability, ctx) = guarded(true);
    for tool in ["write", "edit"] {
        let ToolGate::Deny { reason, held, .. } = gate(&capability, &ctx, tool).await else {
            panic!("{tool} must be refused before the guide is read");
        };
        // lulu's own refusal, not the user's: shown as held.
        assert!(
            matches!(held, Some(capabilities_core::Held::GuideFirst(_))),
            "{held:?}"
        );
        assert!(reason.contains(TEST_GUIDE_FILE), "names the file: {reason}");
        assert!(
            !reason.contains(GUIDE_BODY),
            "never carries its text: {reason}"
        );
    }
    read(&capability, &ctx, TEST_GUIDE_FILE, OK).await;
    for tool in ["write", "edit"] {
        assert!(matches!(
            gate(&capability, &ctx, tool).await,
            ToolGate::Proceed
        ));
    }
}

#[tokio::test]
async fn only_a_write_is_gated() {
    let (_dir, capability, ctx) = guarded(true);
    for tool in [
        "read",
        "bash",
        "text_search",
        "repo_map",
        "web_search",
        "not_a_tool",
    ] {
        let gate = capability
            .before_tool(&ctx, tool, false, &mut Value::Null)
            .await;
        assert!(matches!(gate, ToolGate::Proceed), "{tool}");
    }
}

#[tokio::test]
async fn the_guide_can_be_named_as_the_model_writes_a_path() {
    let (dir, capability, ctx) = guarded(true);
    let absolute = dir.path().join(TEST_GUIDE_FILE).display().to_string();
    for path in [
        format!("./{TEST_GUIDE_FILE}"),
        format!("././{TEST_GUIDE_FILE}"),
        absolute,
    ] {
        ctx.session.state.clear();
        assert!(matches!(
            gate(&capability, &ctx, "write").await,
            ToolGate::Deny { .. }
        ));
        read(&capability, &ctx, &path, OK).await;
        assert!(
            matches!(gate(&capability, &ctx, "write").await, ToolGate::Proceed),
            "{path}"
        );
    }
}

#[tokio::test]
async fn another_file_a_failed_read_or_a_shell_read_does_not_unlock() {
    let (_dir, capability, ctx) = guarded(true);
    read(&capability, &ctx, "src/lib.rs", OK).await;
    read(&capability, &ctx, "docs/AGENTS.md", OK).await;
    read(
        &capability,
        &ctx,
        TEST_GUIDE_FILE,
        r#"{"code":"error","error":"no such file"}"#,
    )
    .await;
    read(
        &capability,
        &ctx,
        TEST_GUIDE_FILE,
        r#"{"code":"error","error":"denied"}"#,
    )
    .await;
    capability
        .after_tool(
            &ctx,
            "bash",
            &json!({ "command": format!("cat {TEST_GUIDE_FILE}") }),
            &mut OK.to_string(),
        )
        .await;
    assert!(matches!(
        gate(&capability, &ctx, "write").await,
        ToolGate::Deny { .. }
    ));
}

#[tokio::test]
async fn each_session_reads_the_guide_once() {
    let (_dir, capability, ctx) = guarded(true);
    let other = CapabilityContext::detached();
    read(&capability, &ctx, TEST_GUIDE_FILE, OK).await;
    assert!(matches!(
        gate(&capability, &ctx, "write").await,
        ToolGate::Proceed
    ));
    assert!(matches!(
        gate(&capability, &other, "write").await,
        ToolGate::Deny { .. }
    ));
    ctx.session.state.clear();
    assert!(matches!(
        gate(&capability, &ctx, "write").await,
        ToolGate::Deny { .. }
    ));
}

#[tokio::test]
async fn a_guide_that_is_gone_since_configure_does_not_lock_writes() {
    let (dir, capability, ctx) = guarded(true);
    assert!(matches!(
        gate(&capability, &ctx, "write").await,
        ToolGate::Deny { .. }
    ));
    std::fs::remove_file(dir.path().join(TEST_GUIDE_FILE)).unwrap();
    assert!(matches!(
        gate(&capability, &ctx, "write").await,
        ToolGate::Proceed
    ));
}

#[tokio::test]
async fn a_call_the_caller_approved_is_not_refused() {
    let (_dir, capability, mut ctx) = guarded(true);
    ctx.call.decision = Some(model::ResumeDecision::Approve);
    assert!(matches!(
        gate(&capability, &ctx, "write").await,
        ToolGate::Proceed
    ));
    ctx.call.decision = Some(model::ResumeDecision::Deny {
        reason: "no".into(),
    });
    assert!(matches!(
        gate(&capability, &ctx, "write").await,
        ToolGate::Deny { .. }
    ));
}

#[tokio::test]
async fn the_guide_itself_is_not_editable_unread_and_another_profiles_guide_is_not_this_ones() {
    let (_dir, capability, ctx) = guarded(true);
    let edit = capability
        .before_tool(&ctx, "edit", false, &mut json!({ "path": TEST_GUIDE_FILE }))
        .await;
    assert!(matches!(edit, ToolGate::Deny { .. }));
    read(&capability, &ctx, "CLAUDE.md", OK).await;
    assert!(matches!(
        gate(&capability, &ctx, "write").await,
        ToolGate::Deny { .. }
    ));
}

#[tokio::test]
async fn a_workspace_with_no_guide_is_unaffected() {
    let (_dir, capability, ctx) = guarded(false);
    assert!(matches!(
        gate(&capability, &ctx, "write").await,
        ToolGate::Proceed
    ));
    assert!(matches!(
        gate(&capability, &ctx, "edit").await,
        ToolGate::Proceed
    ));
}
