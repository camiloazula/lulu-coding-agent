//! Submit tests of where a line goes (a turn, a command, a shell line) and how a shell run ends.

use super::*;
use crate::events::senders::LoopSenders;

/// The block a run that finished ended as.
fn finished(ended: Ended) -> TurnBlock {
    match ended {
        Ended::Finished(block, _) => block,
        Ended::Stopped(block, _) => panic!("stopped: {block:?}"),
    }
}

fn delayed_marker_command(ready: &Path, completed: &Path) -> String {
    format!(
        "printf ready > '{}'; sleep 0.2; printf completed > '{}'",
        ready.display(),
        completed.display()
    )
}

async fn wait_for_file(path: &Path) {
    tokio::time::timeout(Duration::from_secs(30), async {
        while !path.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("shell did not create its ready marker");
}

/// The first turn reserves its session through the agent and waits for
/// the id before it sends the turn, which then names it, as ACP does at
/// `session/new`. Later turns name the same id.
#[tokio::test]
async fn the_first_turn_reserves_its_session_before_it_chats() {
    let mut app = test_app();
    assert!(app.session_id.is_none());
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (local_tx, _local_rx) = mpsc::unbounded_channel();
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let agent = tokio::spawn(async move {
        let Some(AgentOp::ReserveSessionId { reply, .. }) = op_rx.recv().await else {
            panic!("the reservation comes first");
        };
        reply.send(Ok("s-1".to_string())).unwrap();
        op_rx.recv().await
    });

    submit_input(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        "hello".to_string(),
        Vec::new(),
    )
    .await;

    assert!(matches!(
        agent.await.unwrap(),
        Some(AgentOp::Chat { session_id, text, .. }) if session_id == "s-1" && text == "hello"
    ));
    assert_eq!(app.session_id.as_deref(), Some("s-1"));
    assert!(app.turn.is_streaming, "the turn started once it had its id");
}

#[tokio::test]
async fn slash_command_does_not_create_user_bar() {
    let mut app = test_app();
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (local_tx, _local_rx) = mpsc::unbounded_channel();
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = submit_input(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        "/help".to_string(),
        Vec::new(),
    )
    .await;

    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(app.panel, ActivePanel::Keys(_)));
    assert!(app.conversation.transcript.pending_blocks.is_empty());
}

#[tokio::test]
async fn slash_text_with_an_image_is_a_model_turn() {
    let mut app = test_app();
    let (op_tx, mut op_rx) = crate::app::answering_agent(4);
    let (local_tx, _local_rx) = mpsc::unbounded_channel();
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let image = Part::Image {
        media_type: "image/png".to_string(),
        data: "encoded".into(),
    };

    submit_input(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        "/status".to_string(),
        vec![image],
    )
    .await;

    assert!(matches!(app.panel, ActivePanel::None));
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::UserBar { text, verb_len: Some(7) }] if text == "/status"
    ));
    assert!(matches!(
        op_rx.recv().await,
        Some(AgentOp::Chat { text, images, .. }) if text == "/status" && images.len() == 1
    ));
}

#[tokio::test]
async fn shell_text_with_an_image_is_a_model_turn() {
    let mut app = test_app();
    let (op_tx, mut op_rx) = crate::app::answering_agent(4);
    let (local_tx, mut local_rx) = mpsc::unbounded_channel();
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let image = Part::Image {
        media_type: "image/png".to_string(),
        data: "encoded".into(),
    };

    submit_input(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        "!pwd".to_string(),
        vec![image],
    )
    .await;

    assert!(matches!(
        op_rx.recv().await,
        Some(AgentOp::Chat { text, images, .. }) if text == "!pwd" && images.len() == 1
    ));
    assert!(local_rx.try_recv().is_err());
}

#[tokio::test]
async fn chat_send_failure_finishes_stream_with_a_typed_error() {
    let mut app = test_app();
    let (op_tx, op_rx) = mpsc::channel(1);
    drop(op_rx);
    let (local_tx, _local_rx) = mpsc::unbounded_channel();
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    submit_input(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        "hello".to_string(),
        Vec::new(),
    )
    .await;

    assert!(!app.turn.is_streaming);
    assert!(matches!(
        app.conversation.transcript.pending_blocks.last(),
        Some(TurnBlock::Error { text }) if text.contains("agent is unavailable")
    ));
}

#[test]
fn local_slash_classifier_rejects_unknown_prompts_and_paths() {
    let mut app = test_app();
    app.settings
        .slash_commands
        .push(agent::SlashCommandSpec::new("manual-test", "Manual test skill").model_turn());
    app.settings
        .slash_commands
        .push(agent::SlashCommandSpec::new(
            "agent-info",
            "Agent-backed informational command",
        ));
    assert!(is_known_slash_submission(&app, "/status"));
    assert!(is_known_slash_submission(&app, "  /quit"));
    assert!(is_known_slash_submission(&app, "/manual-test details"));
    assert!(!is_known_slash_submission(&app, "/not-a-command"));
    assert!(!is_known_slash_submission(&app, "/Users/me/image.png"));
    // A bare unknown verb is a command attempt (reported as unknown); a
    // path-shaped or on-disk `/...` is chat.
    assert!(is_unknown_command_attempt(&app, "/not-a-command"));
    assert!(is_unknown_command_attempt(&app, "/ls"));
    assert!(!is_unknown_command_attempt(&app, "/status"));
    assert!(!is_unknown_command_attempt(&app, "/Users/me/image.png"));
    // A folder at the top of this disk or drive: `/tmp` is none on Windows.
    let here = std::env::current_dir().unwrap();
    let top = here
        .ancestors()
        .find(|folder| folder.parent().is_some_and(|up| up.parent().is_none()))
        .and_then(Path::file_name)
        .and_then(std::ffi::OsStr::to_str)
        .unwrap();
    assert!(!is_unknown_command_attempt(&app, &format!("/{top}")));
    assert!(!is_unknown_command_attempt(&app, "hello /ls"));
    assert!(is_local_submission(&app, "/status", false));
    assert!(!is_local_submission(&app, "/mcp", false));
    assert!(!is_local_submission(&app, "/status", true));
    assert!(!is_local_submission(&app, "/manual-test details", false));
    assert!(!is_local_submission(&app, "/agent-info", false));
    assert!(is_local_submission(&app, "/not-a-command", false));
    assert!(!is_local_submission(&app, "/Users/me/image.png", false));
    assert!(is_local_submission(&app, "!pwd", false));
    assert!(!is_local_submission(&app, "!pwd", true));
}

#[tokio::test]
async fn shell_command_does_not_create_user_bar() {
    let mut app = test_app();
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (local_tx, mut local_rx) = mpsc::unbounded_channel();
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = submit_input(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        "!printf hi".to_string(),
        Vec::new(),
    )
    .await;

    assert_eq!(action, SlashAction::Continue);
    assert!(app.conversation.transcript.pending_blocks.is_empty());
    let block = tokio::time::timeout(Duration::from_secs(30), local_rx.recv())
        .await
        .expect("local shell result timed out")
        .expect("local shell result channel closed");
    assert!(matches!(
        finished(block),
        TurnBlock::ToolCall {
            name,
            args,
            status: ToolStatus::Done,
            result: Some(result),
            elapsed_ms: Some(_),
            ..
        } if name == "run"
            && args["value"] == "printf hi"
            && result.contains("\"summary\":\"hi\"")
    ));
}

/// `!cmd` runs in the folder of the session's workspace, which the app
/// holds as its own, not in whatever folder the process was started in.
#[tokio::test]
async fn shell_command_runs_in_the_sessions_workspace_folder() {
    let folder = tempfile::tempdir().unwrap();
    let mut app = test_app();
    app.settings.workspace_dirs = Arc::from(vec![folder.path().to_path_buf()]);
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (local_tx, mut local_rx) = mpsc::unbounded_channel();
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    // Git Bash's `pwd` names its own mounts (`/tmp/…`); `-W` names the
    // Windows folder.
    let line = if cfg!(windows) { "!pwd -W" } else { "!pwd" };
    submit_input(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        line.to_string(),
        Vec::new(),
    )
    .await;

    let block = tokio::time::timeout(Duration::from_secs(30), local_rx.recv())
        .await
        .expect("local shell result timed out")
        .expect("local shell result channel closed");
    let wanted = dunce::canonicalize(folder.path()).unwrap();
    let block = finished(block);
    let TurnBlock::ToolCall {
        result: Some(result),
        ..
    } = &block
    else {
        panic!("{block:?}");
    };
    let result: serde_json::Value = serde_json::from_str(result).expect("an envelope");
    let ran_in = result["summary"].as_str().expect("a summary").trim();
    assert_eq!(dunce::canonicalize(ran_in).ok(), Some(wanted), "{block:?}");
}

#[tokio::test]
async fn shell_is_killed_when_the_tui_receiver_closes() {
    let dir = tempfile::tempdir().unwrap();
    let ready = dir.path().join("ready");
    let completed = dir.path().join("completed");
    let (local_tx, local_rx) = mpsc::unbounded_channel();
    let mut runs = agent::shell::Runs::default();
    let task = tokio::spawn(run_local_shell(
        started(
            &mut runs,
            delayed_marker_command(&ready, &completed),
            dir.path(),
            Duration::from_secs(10),
        ),
        local_tx,
    ));

    wait_for_file(&ready).await;
    drop(local_rx);
    tokio::time::timeout(Duration::from_secs(30), task)
        .await
        .expect("shell task did not observe TUI shutdown")
        .expect("shell task panicked");
    tokio::time::sleep(Duration::from_millis(350)).await;

    assert!(!completed.exists(), "shell survived TUI shutdown");
}

#[tokio::test]
async fn shell_is_killed_when_its_task_is_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let ready = dir.path().join("ready");
    let completed = dir.path().join("completed");
    let (local_tx, _local_rx) = mpsc::unbounded_channel();
    let mut runs = agent::shell::Runs::default();
    let task = tokio::spawn(run_local_shell(
        started(
            &mut runs,
            delayed_marker_command(&ready, &completed),
            dir.path(),
            Duration::from_secs(10),
        ),
        local_tx,
    ));

    wait_for_file(&ready).await;
    task.abort();
    assert!(task
        .await
        .expect_err("task should be cancelled")
        .is_cancelled());
    tokio::time::sleep(Duration::from_millis(350)).await;

    assert!(!completed.exists(), "shell survived task cancellation");
}

#[tokio::test]
async fn shell_is_killed_when_it_times_out() {
    let dir = tempfile::tempdir().unwrap();
    let ready = dir.path().join("ready");
    let completed = dir.path().join("completed");
    let (local_tx, mut local_rx) = mpsc::unbounded_channel();
    let mut runs = agent::shell::Runs::default();
    run_local_shell(
        started(
            &mut runs,
            delayed_marker_command(&ready, &completed),
            dir.path(),
            Duration::from_millis(50),
        ),
        local_tx,
    )
    .await;

    let block = finished(local_rx.recv().await.expect("timeout result missing"));
    assert!(matches!(
        block,
        TurnBlock::ToolCall {
            status: ToolStatus::Error,
            result: Some(result),
            ..
        } if result.contains("timed out")
    ));
    tokio::time::sleep(Duration::from_millis(350)).await;

    assert!(!completed.exists(), "shell survived its timeout");
}

#[tokio::test]
async fn chat_submit_still_creates_user_bar() {
    let mut app = test_app();
    let (op_tx, mut op_rx) = crate::app::answering_agent(4);
    let (local_tx, _local_rx) = mpsc::unbounded_channel();
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = submit_input(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        "hello".to_string(),
        Vec::new(),
    )
    .await;

    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::UserBar { text, .. }] if text == "hello"
    ));
    assert!(matches!(
        op_rx.recv().await,
        Some(AgentOp::Chat { text, images, .. }) if text == "hello" && images.is_empty()
    ));
}
