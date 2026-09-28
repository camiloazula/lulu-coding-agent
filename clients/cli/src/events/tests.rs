use std::sync::Arc;

use super::{can_dispatch_queued_turn, session_user_prompts};
use crate::app::{App, PendingAgentReplyKind};
use agent::model::{Message, Part, Role};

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
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        vec![],
    );
    assert!(can_dispatch_queued_turn(&app));

    let generation = app.begin_agent_reply(PendingAgentReplyKind::ModelChange);
    assert!(generation.is_some());
    assert!(!can_dispatch_queued_turn(&app));

    let generation = generation.unwrap();
    let resolution = app.finish_agent_reply(generation, PendingAgentReplyKind::ModelChange);
    assert_eq!(resolution, crate::app::PendingReplyResolution::Active);
    assert!(can_dispatch_queued_turn(&app));
}

/// An app whose session memory is a private temporary store.
fn app_with_memory(memory: Arc<dyn agent::capabilities_core::SessionMemory>) -> App {
    App::new_with_runtime_capabilities(
        None,
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        vec![],
        Arc::from([]),
        crate::app::CapabilityHandles::new(
            capability_browser::register(),
            capability_mcp::register(),
            memory,
            Arc::default(),
        ),
    )
}

#[tokio::test]
async fn session_panel_delete_leaves_no_workspace_directory() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let memory: Arc<dyn agent::capabilities_core::SessionMemory> =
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

    // A bare `d` filters the list (§6.1); `ctrl+d` asks first, and only
    // the answer, `enter`, deletes.
    let action = super::keys::handle_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
    );
    assert!(
        matches!(action, crate::events::keys::KeyAction::None),
        "`ctrl+d` only asks: {action:?}"
    );
    assert_eq!(memory.list_sessions(10).await.len(), 1);
    let action = super::keys::handle_key(&mut app, KeyEvent::from(KeyCode::Enter));
    let crate::events::keys::KeyAction::Panel(crate::panels::PanelAction::DeleteSession(deleted)) =
        action
    else {
        panic!("`enter` answers the question: delete the selected session: {action:?}");
    };
    assert_eq!(deleted, id);
    crate::slash::session::delete_session(&mut app, &op_tx, &deleted).await;

    assert!(memory.list_sessions(10).await.is_empty());
    assert!(!home.path().join(format!("{id}.json")).exists());
    assert!(
        !workspace.path().join(".lulu/sessions").join(&id).exists(),
        "no directory under .lulu/sessions may survive for a deleted session"
    );
}

/// A saved one-message session in `workspace`, returned by id.
async fn saved_session(
    memory: &Arc<dyn agent::capabilities_core::SessionMemory>,
    workspace: &std::path::Path,
) -> String {
    let id = memory.reserve_session_id(workspace).await.unwrap();
    memory
        .save_transcript(
            &id,
            &[Message::user("keep me")],
            "openai:test",
            &workspace.to_string_lossy(),
        )
        .await
        .unwrap();
    id
}

/// The last command row's tone and message.
fn last_command_row(app: &App) -> (crate::turn::ToolStatus, String) {
    match app.conversation.pending_blocks.last() {
        Some(crate::turn::TurnBlock::ToolCall { status, result, .. }) => {
            (status.clone(), result.clone().unwrap_or_default())
        }
        other => panic!("expected a command row, got {other:?}"),
    }
}

#[tokio::test]
async fn deleting_the_active_session_mid_turn_is_refused() {
    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let memory: Arc<dyn agent::capabilities_core::SessionMemory> =
        Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf()));
    let id = saved_session(&memory, workspace.path()).await;

    let mut app = app_with_memory(memory.clone());
    app.session_id = Some(id.clone());
    app.turn.is_streaming = true;
    let (op_tx, mut op_rx) = tokio::sync::mpsc::channel(4);
    let (pending_tx, _pending_rx) = tokio::sync::mpsc::unbounded_channel();
    crate::slash::handle_slash(
        &mut app,
        &op_tx,
        &pending_tx,
        &format!("/session delete {id}"),
    )
    .await;

    // The turn in flight would save the conversation back under the id, so
    // the delete must not happen at all.
    assert!(memory.load_transcript(&id).await.is_ok());
    assert_eq!(app.session_id.as_deref(), Some(id.as_str()));
    assert!(op_rx.try_recv().is_err(), "a refused delete sends no op");
    let (status, message) = last_command_row(&app);
    assert_eq!(status, crate::turn::ToolStatus::Warning);
    assert!(message.contains("is in use"), "{message}");
}

#[tokio::test]
async fn deleting_the_active_session_when_idle_starts_a_new_one() {
    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let memory: Arc<dyn agent::capabilities_core::SessionMemory> =
        Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf()));
    let id = saved_session(&memory, workspace.path()).await;

    let mut app = app_with_memory(memory.clone());
    app.session_id = Some(id.clone());
    app.conversation.last_response = "old answer".to_string();
    let (op_tx, mut op_rx) = tokio::sync::mpsc::channel(4);
    let (pending_tx, _pending_rx) = tokio::sync::mpsc::unbounded_channel();
    crate::slash::handle_slash(
        &mut app,
        &op_tx,
        &pending_tx,
        &format!("/session delete {id}"),
    )
    .await;

    assert!(memory.list_sessions(10).await.is_empty());
    // Exactly as `/clear`: the next message must not name the deleted id,
    // and the old conversation is gone from the screen.
    assert_eq!(app.session_id, None);
    assert!(app.conversation.last_response.is_empty());
    assert!(matches!(op_rx.try_recv(), Ok(agent::AgentOp::NewSession)));
    let (status, message) = last_command_row(&app);
    assert_eq!(status, crate::turn::ToolStatus::Done);
    assert!(message.contains(&id), "{message}");
}

#[tokio::test]
async fn the_picker_drops_a_row_only_when_its_session_is_gone() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let memory: Arc<dyn agent::capabilities_core::SessionMemory> =
        Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf()));
    let id = saved_session(&memory, workspace.path()).await;

    let mut app = app_with_memory(memory.clone());
    app.session_id = Some(id.clone());
    app.turn.is_streaming = true;
    let (op_tx, _op_rx) = tokio::sync::mpsc::channel(4);
    let (pending_tx, _pending_rx) = tokio::sync::mpsc::unbounded_channel();
    crate::slash::handle_slash(&mut app, &op_tx, &pending_tx, "/session").await;
    let picker_ids = |app: &App| match &app.panel {
        crate::panels::ActivePanel::Session(panel) => panel
            .session_ids()
            .into_iter()
            .map(str::to_string)
            .collect::<Vec<_>>(),
        _ => panic!("the picker stays open"),
    };

    let press_delete = |app: &mut App| {
        super::keys::handle_key(
            app,
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
        );
        match super::keys::handle_key(app, KeyEvent::from(KeyCode::Enter)) {
            crate::events::keys::KeyAction::Panel(crate::panels::PanelAction::DeleteSession(
                deleted,
            )) => deleted,
            action => panic!("`ctrl+d enter` deletes the selected session: {action:?}"),
        }
    };

    // Refused mid-turn: the session and its row both stay.
    let deleted = press_delete(&mut app);
    crate::slash::session::delete_session(&mut app, &op_tx, &deleted).await;
    assert_eq!(picker_ids(&app), std::slice::from_ref(&id));
    assert!(memory.load_transcript(&id).await.is_ok());

    // Once the turn is over the same key deletes it, and the row goes.
    app.turn.is_streaming = false;
    let deleted = press_delete(&mut app);
    crate::slash::session::delete_session(&mut app, &op_tx, &deleted).await;
    assert!(picker_ids(&app).is_empty());
    assert!(memory.list_sessions(10).await.is_empty());
}
