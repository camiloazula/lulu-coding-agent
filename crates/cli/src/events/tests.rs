use std::sync::Arc;

use super::{can_dispatch_queued_turn, session_user_prompts};
use crate::app::{App, PendingEngineReplyKind};
use model::{Message, Part, Role};

fn msg(role: Role, parts: Vec<Part>) -> Message {
    Message::new(role, parts)
}

fn text(s: &str) -> Part {
    Part::Text { content: s.into() }
}

#[test]
fn extracts_user_prompts_in_order_skipping_non_user_and_tool_results() {
    let messages = vec![
        msg(
            Role::System,
            vec![text("you are LULU - Local Coding Agent")],
        ),
        msg(Role::User, vec![text("first prompt")]),
        msg(Role::Assistant, vec![text("a reply")]),
        // Tool-result turn: User role but a ToolResult part, no Text → skip.
        msg(
            Role::User,
            vec![Part::ToolResult {
                call_id: "c1".into(),
                content: "tool output".into(),
            }],
        ),
        msg(Role::User, vec![text("  second prompt  ")]),
    ];
    assert_eq!(
        session_user_prompts(&messages),
        vec!["first prompt".to_string(), "second prompt".to_string()],
    );
}

#[test]
fn keeps_only_text_from_a_mixed_user_message() {
    // A prompt with an attached image: keep the typed text, drop the image.
    let messages = vec![msg(
        Role::User,
        vec![
            text("look at this"),
            Part::Image {
                media_type: "image/png".into(),
                data: "base64".into(),
            },
        ],
    )];
    assert_eq!(session_user_prompts(&messages), vec!["look at this"]);
}

#[test]
fn queued_turn_waits_for_deferred_config_rebuild_reply() {
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(config::Config::default()),
        Arc::new(config::Config::default()),
        None,
        vec![],
    );
    assert!(can_dispatch_queued_turn(&app));

    let generation = app.begin_engine_reply(PendingEngineReplyKind::ModelChange);
    assert!(generation.is_some());
    assert!(!can_dispatch_queued_turn(&app));

    let generation = generation.unwrap();
    let resolution = app.finish_engine_reply(generation, PendingEngineReplyKind::ModelChange);
    assert_eq!(resolution, crate::app::PendingReplyResolution::Active);
    assert!(can_dispatch_queued_turn(&app));
}

/// An app whose session memory is a private temporary store.
fn app_with_memory(memory: Arc<dyn capabilities_core::SessionMemory>) -> App {
    App::new_with_runtime_capabilities(
        None,
        Arc::new(config::Config::default()),
        Arc::new(config::Config::default()),
        None,
        vec![],
        Arc::from([]),
        crate::app::CapabilityHandles::new(
            capability_browser::register(),
            capability_mcp::register(),
            memory,
        ),
    )
}

#[tokio::test]
async fn session_panel_delete_leaves_no_workspace_directory() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let memory: Arc<dyn capabilities_core::SessionMemory> =
        Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf()));
    let id = memory.reserve_session_id(workspace.path()).await.unwrap();
    let layout = memory.layout(&id).unwrap();
    std::fs::create_dir_all(workspace.path().join(&layout.tool_cache)).unwrap();
    std::fs::write(workspace.path().join(&layout.tool_cache).join("a.txt"), "x").unwrap();
    memory
        .save_transcript(
            &id,
            &[Message::user("spilled work")],
            "openai:test",
            &workspace.path().to_string_lossy(),
        )
        .await
        .unwrap();

    let mut app = app_with_memory(memory.clone());
    let (op_tx, _op_rx) = tokio::sync::mpsc::channel(1);
    let (pending_tx, _pending_rx) = tokio::sync::mpsc::unbounded_channel();
    crate::slash::handle_slash(&mut app, &op_tx, &pending_tx, "/session").await;
    assert!(matches!(app.panel, crate::panels::ActivePanel::Session(_)));

    let action = super::keys::handle_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
    );
    let crate::events::keys::KeyAction::Panel(crate::panels::PanelAction::DeleteSession(deleted)) =
        action
    else {
        panic!("`d` in the picker asks to delete the selected session: {action:?}");
    };
    assert_eq!(deleted, id);
    crate::slash::session::delete_session(&mut app, &deleted).await;

    assert!(memory.list_sessions(10).await.is_empty());
    assert!(!home.path().join(format!("{id}.json")).exists());
    assert!(
        !workspace.path().join(".lulu/sessions").join(&id).exists(),
        "no directory under .lulu/sessions may survive for a deleted session"
    );
}
