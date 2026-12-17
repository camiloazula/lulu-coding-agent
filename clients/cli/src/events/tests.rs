use std::sync::Arc;

use super::{can_dispatch_queued_turn, session_user_prompts};
use crate::app::{App, PendingAgentReplyKind};
use crate::events::senders::LoopSenders;
use agent::model::{Message, Part, Role};

fn message(role: Role, parts: Vec<Part>) -> Message {
    Message::new(role, parts)
}

fn text(words: &str) -> Part {
    Part::Text {
        content: words.into(),
    }
}

#[test]
fn extracts_user_prompts_in_order_skipping_non_user_and_tool_results() {
    let messages = vec![
        message(
            Role::System,
            vec![text("you are LULU - Local Coding Agent")],
        ),
        message(Role::User, vec![text("first prompt")]),
        message(Role::Assistant, vec![text("a reply")]),
        // Tool-result turn: User role but a ToolResult part, no Text → skip.
        message(
            Role::User,
            vec![Part::ToolResult {
                call_id: "c1".into(),
                content: "tool output".into(),
            }],
        ),
        message(Role::User, vec![text("  second prompt  ")]),
    ];
    assert_eq!(
        session_user_prompts(&messages),
        vec!["first prompt".to_string(), "second prompt".to_string()],
    );
}

#[test]
fn keeps_only_text_from_a_mixed_user_message() {
    // A prompt with an attached image: keep the typed text, drop the image.
    let messages = vec![message(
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

/// A saved `!cmd` run is a text part after the words typed (§9.18): history
/// recalls the words, never the run, also when no words were typed and the
/// run is the message's first text part (an image sent alone carries no
/// empty one, `Message::user_with_images`).
#[test]
fn recalls_the_typed_words_not_a_saved_shell_run() {
    let run = |command: &str| {
        let run = agent::shell::ShellRun {
            block: agent::shell::local_tool_block(
                agent::turn::LOCAL_RUN,
                serde_json::json!({ "value": command }),
                agent::turn::ToolStatus::Error,
                "exit 1",
                None,
            ),
            during_turn: false,
            printed: false,
        };
        text(&run.for_model(1_000))
    };
    let image = Part::Image {
        media_type: "image/png".into(),
        data: "base64".into(),
    };
    let messages = vec![
        message(Role::User, vec![text("fix it"), run("make")]),
        message(Role::Assistant, vec![text("Fixed.")]),
        Message::user_with_images("", vec![image, run("make test")]),
        message(Role::Assistant, vec![text("A picture.")]),
    ];
    assert_eq!(session_user_prompts(&messages), vec!["fix it"]);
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
    App::new_with_runtime_capabilities(crate::app::AppSeed {
        model: None,
        cfg: Arc::new(agent::Config::default()),
        global_cfg: Arc::new(agent::Config::default()),
        session_id: None,
        slash_commands: vec![],
        workspace_dirs: Arc::from([]),
        capabilities: crate::app::CapabilityHandles::new(
            capability_mcp::McpCapability::shared(),
            memory,
            Arc::default(),
        ),
    })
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
    crate::slash::run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/session",
    )
    .await;
    assert!(matches!(app.panel, crate::panels::ActivePanel::Session(_)));

    // A bare `d` filters the list (§6.1); `ctrl+d` asks first, and only
    // the answer, `enter`, deletes.
    let action = super::key_events::press_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
    );
    assert!(
        matches!(action, crate::events::key_events::KeyAction::None),
        "`ctrl+d` only asks: {action:?}"
    );
    assert_eq!(memory.list_sessions(10).await.len(), 1);
    let action = super::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Enter));
    let crate::events::key_events::KeyAction::Panel(crate::panels::PanelAction::DeleteSession(
        deleted,
    )) = action
    else {
        panic!("`enter` answers the question: delete the selected session: {action:?}");
    };
    assert_eq!(deleted, id);
    crate::slash::session_commands::delete_session(&mut app, &op_tx, &deleted).await;

    assert!(memory.list_sessions(10).await.is_empty());
    assert!(!home.path().join(format!("{id}.jsonl")).exists());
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

/// An app whose agent works in `here`, with `memory`'s sessions.
fn app_in(memory: Arc<dyn agent::capabilities_core::SessionMemory>, here: &std::path::Path) -> App {
    App::new_with_runtime_capabilities(crate::app::AppSeed {
        model: None,
        cfg: Arc::new(agent::Config::default()),
        global_cfg: Arc::new(agent::Config::default()),
        session_id: None,
        slash_commands: vec![],
        workspace_dirs: Arc::from([here.to_path_buf()]),
        capabilities: crate::app::CapabilityHandles::new(
            capability_mcp::McpCapability::shared(),
            memory,
            Arc::default(),
        ),
    })
}

/// `/resume` of a session saved in another folder is refused, naming where it
/// runs: this agent works in the folder lulu started in. One saved here loads,
/// and one that recorded no folder loads here and says so
/// (`agent::session_folder::load_here`).
#[tokio::test]
async fn resume_loads_a_session_saved_here_and_refuses_one_saved_elsewhere() {
    let home = tempfile::TempDir::new().unwrap();
    let here = tempfile::TempDir::new().unwrap();
    let elsewhere = tempfile::TempDir::new().unwrap();
    let memory: Arc<dyn agent::capabilities_core::SessionMemory> =
        Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf()));
    let saved_here = saved_session(&memory, here.path()).await;
    let saved_elsewhere = saved_session(&memory, elsewhere.path()).await;
    let unrecorded = memory.reserve_session_id(here.path()).await.unwrap();
    memory
        .save_transcript(&unrecorded, &[Message::user("keep me")], "openai:test", "")
        .await
        .unwrap();

    let mut app = app_in(memory.clone(), here.path());
    let (op_tx, mut op_rx) = tokio::sync::mpsc::channel(4);
    let (pending_tx, _pending_rx) = tokio::sync::mpsc::unbounded_channel();

    crate::slash::run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        &format!("/resume {saved_elsewhere}"),
    )
    .await;
    assert!(op_rx.try_recv().is_err(), "nothing is loaded");
    assert!(app.pending_reply.pending.is_none(), "nothing waits");
    assert!(app.pending_reply.loading.is_none());
    let (notice, message) = last_command_row(&app);
    assert!(!notice, "a refusal of the load is an error");
    assert_eq!(
        message,
        format!(
            "Session {saved_elsewhere} was saved in {} and runs there, not in {}. Open it with \
             lulu --session {saved_elsewhere}.",
            elsewhere.path().display(),
            here.path().display()
        )
    );

    crate::events::pending_reply::start_session_load(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        saved_here.clone(),
    )
    .await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(agent::AgentOp::LoadSession { session_id, .. }) if session_id == saved_here
    ));
    app.pending_reply.pending = None;
    app.pending_reply.loading = None;

    crate::events::pending_reply::start_session_load(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        unrecorded.clone(),
    )
    .await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(agent::AgentOp::LoadSession { session_id, .. }) if session_id == unrecorded
    ));
    let (notice, message) = last_command_row(&app);
    assert!(notice);
    assert_eq!(
        message,
        format!(
            "Session {unrecorded} has no saved folder; it runs here, in {}.",
            here.path().display()
        )
    );
}

/// The last result: a notice (`true`) or an error (`false`), and its words.
fn last_command_row(app: &App) -> (bool, String) {
    match app.conversation.transcript.pending_blocks.last() {
        Some(crate::turn::TurnBlock::System { text }) => (true, text.clone()),
        Some(crate::turn::TurnBlock::Error { text }) => (false, text.clone()),
        other => panic!("expected a notice or an error, got {other:?}"),
    }
}

/// `/session delete <id>`: it asks first (§9.11), naming the session and
/// its title, and deletes nothing until `enter` answers; then the run loop's
/// work for the confirmed delete.
async fn delete_after_confirming(
    app: &mut App,
    memory: &Arc<dyn agent::capabilities_core::SessionMemory>,
    op_tx: &tokio::sync::mpsc::Sender<agent::AgentOp>,
    id: &str,
) {
    let (pending_tx, _pending_rx) = tokio::sync::mpsc::unbounded_channel();
    crate::slash::run_slash(
        app,
        &LoopSenders::for_test(op_tx, &pending_tx),
        &format!("/session delete {id}"),
    )
    .await;
    let asked = app.confirmation.clone().expect("a delete asks first");
    assert_eq!(asked.question, format!("Delete session {id}"));
    assert_eq!(asked.detail, "keep me");
    assert!(
        memory.load_transcript(id).await.is_ok(),
        "nothing deleted yet"
    );
    let enter = crossterm::event::KeyEvent::from(crossterm::event::KeyCode::Enter);
    match crate::events::key_events::press_key(app, enter) {
        super::key_events::KeyAction::Confirm(crate::app::question::Confirmed::DeleteSession(
            confirmed,
        )) => crate::slash::session_commands::delete_session(app, op_tx, &confirmed).await,
        other => panic!("enter confirms the delete, got {other:?}"),
    }
    assert!(app.confirmation.is_none());
}

/// `esc` keeps the session: the question closes and nothing is deleted.
#[tokio::test]
async fn a_session_delete_asks_and_esc_keeps_it() {
    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let memory: Arc<dyn agent::capabilities_core::SessionMemory> =
        Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf()));
    let id = saved_session(&memory, workspace.path()).await;
    let mut app = app_with_memory(memory.clone());
    let (op_tx, _op_rx) = tokio::sync::mpsc::channel(4);
    let (pending_tx, _pending_rx) = tokio::sync::mpsc::unbounded_channel();
    crate::slash::run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        &format!("/resume delete {id}"),
    )
    .await;
    assert!(app.confirmation.is_some(), "a delete asks first");
    let esc = crossterm::event::KeyEvent::from(crossterm::event::KeyCode::Esc);
    assert!(matches!(
        crate::events::key_events::press_key(&mut app, esc),
        super::key_events::KeyAction::None
    ));
    assert!(app.confirmation.is_none());
    assert!(memory.load_transcript(&id).await.is_ok(), "kept");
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
    delete_after_confirming(&mut app, &memory, &op_tx, &id).await;

    // The turn in flight would save the conversation back under the id, so
    // the delete must not happen at all.
    assert!(memory.load_transcript(&id).await.is_ok());
    assert_eq!(app.session_id.as_deref(), Some(id.as_str()));
    assert!(op_rx.try_recv().is_err(), "a refused delete sends no op");
    let (notice, message) = last_command_row(&app);
    assert!(notice, "a refusal is a notice, not a failure");
    assert!(message.contains("is in use"), "{message}");
}

/// `/resume`'s picker can delete the session another `/resume` is loading:
/// the load would find it gone. It is refused like the active one, and
/// allowed once the load has landed.
#[tokio::test]
async fn deleting_the_session_being_loaded_is_refused() {
    let home = tempfile::TempDir::new().unwrap();
    let workspace = tempfile::TempDir::new().unwrap();
    let memory: Arc<dyn agent::capabilities_core::SessionMemory> =
        Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf()));
    let id = saved_session(&memory, workspace.path()).await;
    let other = saved_session(&memory, workspace.path()).await;

    let mut app = app_with_memory(memory.clone());
    app.session_id = Some(other.clone());
    let (op_tx, mut op_rx) = tokio::sync::mpsc::channel(4);
    let (pending_tx, _pending_rx) = tokio::sync::mpsc::unbounded_channel();
    crate::events::pending_reply::start_session_load(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        id.clone(),
    )
    .await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(agent::AgentOp::LoadSession { .. })
    ));

    delete_after_confirming(&mut app, &memory, &op_tx, &id).await;
    assert!(memory.load_transcript(&id).await.is_ok(), "kept");
    assert_eq!(app.session_id.as_deref(), Some(other.as_str()));
    assert!(op_rx.try_recv().is_err(), "a refused delete sends no op");
    let (notice, message) = last_command_row(&app);
    assert!(notice, "a refusal is a notice, not a failure");
    assert!(message.contains("is being loaded"), "{message}");

    // A session the load is not switching to is not held by it.
    crate::slash::session_commands::delete_session(&mut app, &op_tx, "20260101-someone-else").await;
    let (_, message) = last_command_row(&app);
    assert!(message.contains("not found"), "{message}");

    // Once the load has landed or failed nothing is switching to it.
    app.pending_reply.loading = None;
    delete_after_confirming(&mut app, &memory, &op_tx, &id).await;
    assert!(memory.load_transcript(&id).await.is_err(), "deleted");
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
    app.conversation.transcript.reply_so_far.last_response = "old answer".to_string();
    let (op_tx, mut op_rx) = tokio::sync::mpsc::channel(4);
    delete_after_confirming(&mut app, &memory, &op_tx, &id).await;

    assert!(memory.list_sessions(10).await.is_empty());
    // Exactly as `/clear`: the next message must not name the deleted id,
    // and the old conversation is gone from the screen.
    assert_eq!(app.session_id, None);
    assert!(app
        .conversation
        .transcript
        .reply_so_far
        .last_response
        .is_empty());
    assert!(matches!(op_rx.try_recv(), Ok(agent::AgentOp::NewSession)));
    let (notice, message) = last_command_row(&app);
    assert!(notice);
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
    crate::slash::run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/session",
    )
    .await;
    let picker_ids = |app: &App| match &app.panel {
        crate::panels::ActivePanel::Session(panel) => panel
            .session_ids()
            .into_iter()
            .map(str::to_string)
            .collect::<Vec<_>>(),
        _ => panic!("the picker stays open"),
    };

    let press_delete = |app: &mut App| {
        super::key_events::press_key(
            app,
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
        );
        match super::key_events::press_key(app, KeyEvent::from(KeyCode::Enter)) {
            crate::events::key_events::KeyAction::Panel(
                crate::panels::PanelAction::DeleteSession(deleted),
            ) => deleted,
            action => panic!("`ctrl+d enter` deletes the selected session: {action:?}"),
        }
    };

    // Refused mid-turn: the session and its row both stay.
    let deleted = press_delete(&mut app);
    crate::slash::session_commands::delete_session(&mut app, &op_tx, &deleted).await;
    assert_eq!(picker_ids(&app), std::slice::from_ref(&id));
    assert!(memory.load_transcript(&id).await.is_ok());

    // Once the turn is over the same key deletes it, and the row goes.
    app.turn.is_streaming = false;
    let deleted = press_delete(&mut app);
    crate::slash::session_commands::delete_session(&mut app, &op_tx, &deleted).await;
    assert!(picker_ids(&app).is_empty());
    assert!(memory.list_sessions(10).await.is_empty());
}

/// The detail view on the alternate screen (§2, §9.15): `ctrl+o` opens it
/// full screen over the last step, `→` reaches a step that settled
/// meanwhile, and nothing is printed into scrollback while it is open; `esc`
/// returns to the inline viewport where it was, repainted, and prints what
/// settled.
#[test]
fn the_detail_view_leaves_the_inline_viewport_intact() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::layout::Rect;

    use super::key_events::press_key;
    use crate::app::detail_view::tests::run;
    use crate::runtime::terminal::{tests::CaptureBackend, InlineTerminal};

    let mut terminal = InlineTerminal::with_options(CaptureBackend::new(80, 30)).unwrap();
    terminal.set_viewport_area(Rect::new(0, 29, 80, 1));
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        vec![],
    );
    app.conversation
        .transcript
        .pending_blocks
        .push(run("first", 3));
    super::flush_and_draw(&mut terminal, &mut app).unwrap();
    let inline = terminal.viewport_area();
    let printed = app.conversation.transcript.transcript_cells.len();
    assert_eq!(printed, 1);

    press_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL),
    );
    super::flush_and_draw(&mut terminal, &mut app).unwrap();
    assert!(terminal.in_alternate_screen());
    assert_eq!(terminal.viewport_area(), Rect::new(0, 0, 80, 30));
    let written = terminal.backend().written();
    assert!(written.contains("\x1b[?1049h"));
    assert!(written.contains("step 1 of 1"), "{written:?}");

    // A step settles: counted, not printed.
    app.conversation
        .transcript
        .pending_blocks
        .push(run("second", 1));
    press_key(&mut app, KeyEvent::from(KeyCode::Right));
    super::flush_and_draw(&mut terminal, &mut app).unwrap();
    let (content, count) = app.detail_content().unwrap();
    assert_eq!((content.counter.as_str(), count), ("step 2 of 2", 2));
    assert!(terminal.in_alternate_screen());
    assert_eq!(app.conversation.transcript.transcript_cells.len(), printed);
    assert_eq!(app.conversation.transcript.pending_blocks.len(), 1);

    let mark = terminal.backend().written().len();
    press_key(&mut app, KeyEvent::from(KeyCode::Esc));
    assert!(app.detail.is_none());
    terminal.leave_alternate_screen().unwrap();
    assert_eq!(terminal.viewport_area(), inline, "intact");
    super::flush_and_draw(&mut terminal, &mut app).unwrap();
    let after = terminal.backend().written()[mark..].to_string();
    assert!(after.contains("\x1b[?1049l"), "{after:?}");
    assert!(after.contains("Ask Lulu anything"), "repainted: {after:?}");
    assert_eq!(
        app.conversation.transcript.transcript_cells.len(),
        printed + 1,
        "printed once back"
    );
    assert!(app.conversation.transcript.pending_blocks.is_empty());
    assert!(!terminal.in_alternate_screen());
    assert_eq!(terminal.viewport_area().bottom(), 30);
}

/// `/expand` opens the same full-screen view as `ctrl+o` (§9.15), on the
/// last step; `esc` returns to the inline viewport where it was.
#[tokio::test]
async fn expand_leaves_the_inline_viewport_intact() {
    use crossterm::event::{KeyCode, KeyEvent};
    use ratatui::layout::Rect;

    use super::key_events::press_key;
    use crate::app::detail_view::tests::run;
    use crate::runtime::terminal::{tests::CaptureBackend, InlineTerminal};

    let mut terminal = InlineTerminal::with_options(CaptureBackend::new(80, 30)).unwrap();
    terminal.set_viewport_area(Rect::new(0, 29, 80, 1));
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        vec![],
    );
    app.conversation
        .transcript
        .pending_blocks
        .push(run("first", 3));
    app.conversation
        .transcript
        .pending_blocks
        .push(run("second", 2));
    super::flush_and_draw(&mut terminal, &mut app).unwrap();
    let inline = terminal.viewport_area();
    let printed = app.conversation.transcript.transcript_cells.len();

    let (op_tx, _op_rx) = tokio::sync::mpsc::channel(1);
    let (pending_tx, _pending_rx) = tokio::sync::mpsc::unbounded_channel();
    crate::slash::run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/expand",
    )
    .await;
    super::flush_and_draw(&mut terminal, &mut app).unwrap();
    assert!(terminal.in_alternate_screen());
    assert_eq!(terminal.viewport_area(), Rect::new(0, 0, 80, 30));
    assert!(terminal.backend().written().contains("step 2 of 2"));

    let mark = terminal.backend().written().len();
    press_key(&mut app, KeyEvent::from(KeyCode::Esc));
    assert!(app.detail.is_none());
    terminal.leave_alternate_screen().unwrap();
    assert_eq!(terminal.viewport_area(), inline, "intact");
    super::flush_and_draw(&mut terminal, &mut app).unwrap();
    let after = terminal.backend().written()[mark..].to_string();
    assert!(after.contains("Ask Lulu anything"), "repainted: {after:?}");
    assert_eq!(app.conversation.transcript.transcript_cells.len(), printed);
    assert!(!terminal.in_alternate_screen());
}

/// Idle at the prompt the loop still redraws on every tick (the config
/// watcher, §4 Cursor): those frames write nothing at all, so the blinking
/// cursor is left alone and keeps blinking. A key typed puts it back.
#[test]
fn an_idle_prompt_writes_nothing_between_ticks() {
    use crossterm::event::{KeyCode, KeyEvent};
    use ratatui::layout::Rect;

    use super::key_events::press_key;
    use crate::runtime::terminal::{
        tests::{CaptureBackend, CursorCall},
        InlineTerminal,
    };

    let mut terminal = InlineTerminal::with_options(CaptureBackend::new(80, 30)).unwrap();
    terminal.set_viewport_area(Rect::new(0, 29, 80, 1));
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        vec![],
    );
    let idle = |terminal: &mut InlineTerminal<CaptureBackend>, app: &mut App| {
        super::flush_and_draw(terminal, app).unwrap();
        let written = terminal.backend().written().len();
        let calls = terminal.backend().cursor_calls().len();
        for _ in 0..3 {
            super::flush_and_draw(terminal, app).unwrap();
        }
        assert_eq!(terminal.backend().written().len(), written);
        assert_eq!(terminal.backend().cursor_calls().len(), calls);
        terminal.backend().cursor_calls()
    };
    let calls = idle(&mut terminal, &mut app);
    assert!(
        matches!(
            calls.as_slice(),
            [.., CursorCall::MoveTo(..), CursorCall::Show]
        ),
        "{calls:?}"
    );

    press_key(&mut app, KeyEvent::from(KeyCode::Char('h')));
    let before = calls.len();
    let calls = idle(&mut terminal, &mut app);
    assert!(
        matches!(
            calls[before..],
            [.., CursorCall::MoveTo(..), CursorCall::Show]
        ),
        "{calls:?}"
    );
}

/// On a terminal known to draw the progress bar, a turn sets it once, the
/// frames while it runs add nothing inside a second and send it again after
/// one, and the turn's end takes it down once. Timed with the test's own
/// instants, never the clock.
#[test]
fn a_turn_sets_the_progress_bar_once_and_its_end_takes_it_down() {
    use std::time::{Duration, Instant};

    use ratatui::layout::Rect;

    use crate::runtime::terminal::{
        tests::{own_progress_flag, CaptureBackend},
        InlineTerminal,
    };

    const WORKING: &str = "\x1b]9;4;3;\x1b\\";
    const OFF: &str = "\x1b]9;4;0;\x1b\\";

    let mut terminal = InlineTerminal::with_options(CaptureBackend::new(80, 30))
        .unwrap()
        .with_progress_flag(own_progress_flag());
    terminal.set_viewport_area(Rect::new(0, 29, 80, 1));
    terminal.enable_progress_bar();
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        vec![],
    );
    let t0 = Instant::now();
    let at = |ms: u64| t0 + Duration::from_millis(ms);
    let count = |terminal: &InlineTerminal<CaptureBackend>, bar: &str| {
        terminal.backend().written().matches(bar).count()
    };
    super::flush_and_draw_at(&mut terminal, &mut app, at(0)).unwrap();
    assert!(!terminal.backend().written().contains("\x1b]9;4"));

    app.start_turn("hello".to_string(), None);
    for ms in [100, 180, 260, 900] {
        super::flush_and_draw_at(&mut terminal, &mut app, at(ms)).unwrap();
    }
    assert_eq!(count(&terminal, WORKING), 1, "set once");
    assert_eq!(count(&terminal, OFF), 0);

    super::flush_and_draw_at(&mut terminal, &mut app, at(1100)).unwrap();
    assert_eq!(count(&terminal, WORKING), 2, "kept alive after a second");
    assert_eq!(count(&terminal, OFF), 0);

    app.finish_stream();
    for ms in [1180, 1260, 6000, 20_000] {
        super::flush_and_draw_at(&mut terminal, &mut app, at(ms)).unwrap();
    }
    assert_eq!(count(&terminal, WORKING), 2);
    assert_eq!(count(&terminal, OFF), 1, "taken down once");
}

mod loop_frames;
mod loop_steps;
