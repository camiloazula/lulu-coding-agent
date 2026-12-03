//! Submit handler — slash dispatch, !shell-bang, normal chat kick-off.

use std::future::Future;
use std::path::PathBuf;
use std::time::Duration;

use agent::shell::Ended;
use agent::AgentOp;
use agent::Part;
use tokio::sync::mpsc;

use crate::app::App;
use crate::events::pending_reply::PendingReplySender;
use crate::slash;
use crate::slash::SlashAction;
#[cfg(test)]
use crate::turn::{local_tool_block, ToolStatus, TurnBlock};

/// Hard cap on a `!cmd` shell escape so a runaway command (`!sleep 999`,
/// `!cat /dev/zero`) can't tie up the spawned task forever.
const LOCAL_SHELL_TIMEOUT: Duration = agent::shell::TIMEOUT;

/// Spawn a `!cmd` shell escape off the run loop. How it ends is delivered
/// back over `local_tx`, which the run loop drains and pushes into
/// scrollback. Running it on a task (rather than awaiting inline) keeps the UI
/// responsive while the command runs.
pub(crate) fn spawn_local_shell(
    run: impl Future<Output = Option<Ended>> + Send + 'static,
    local_tx: &mpsc::UnboundedSender<Ended>,
) {
    tokio::spawn(run_local_shell(run, local_tx.clone()));
}

/// The run itself is `agent::shell::Runs::start`, the same in every frontend,
/// which `esc` stops through `Runs::stop`; what is the terminal's is that the
/// run goes with the UI: `local_rx` belongs to the run loop, so its closure
/// means quit, signal, or run-loop failure, and the shell escape is cancelled
/// with it (the child is killed on drop).
async fn run_local_shell(
    run: impl Future<Output = Option<Ended>>,
    local_tx: mpsc::UnboundedSender<Ended>,
) {
    let ended = tokio::select! {
        biased;
        () = local_tx.closed() => return,
        ended = run => ended,
    };
    // Receiver gone only if the loop is shutting down — nothing to do. A run
    // that ends as nothing was dropped with its conversation.
    if let Some(ended) = ended {
        let _ = local_tx.send(ended);
    }
}

pub(crate) async fn handle_submit(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    local_tx: &mpsc::UnboundedSender<Ended>,
    pending_tx: &PendingReplySender,
    text: String,
    images: Vec<Part>,
) -> SlashAction {
    // A message is going: the hint row has had its time (§9.2). `/clear`
    // below starts a new session, which shows it again.
    app.spend_hint_row();
    let trimmed = text.trim();
    // What the model and a `!cmd` get: each paste chip swapped for its text
    // (§9.1); a slash command gets its arguments back in `handle_slash`. What
    // kind of message it is, and what the transcript shows, stay with the
    // chips, so a pasted `/etc/hosts` is never taken for a command.
    let expanded = app.expand_pastes(&text);
    // A leading '/' is a slash command when its verb is one lulu dispatches
    // (`slash::is_known_verb`, the same set as `handle_slash`), or when it is a
    // bare `/word` that cannot be a path: that is a command attempt, and
    // `handle_slash` reports it as an unknown command, an error row.
    // A dropped/absolute file path (`/Users/me/shot.png`) still falls through
    // to normal chat, where `expand_at_refs` inlines it as an image. We do NOT
    // mutate the paste or auto-`@`-prefix anything (that would silently read
    // files; see git history).
    if images.is_empty()
        && (is_known_slash_submission(app, trimmed) || is_unknown_command_attempt(app, trimmed))
    {
        // Slash commands are local UI actions. They open panels, update config,
        // or dispatch agent ops; they should not create a visible conversation
        // turn in the TUI. A prompt with an image is always a model turn, which
        // matches ACP and prevents an attachment from being discarded silently.
        return slash::handle_slash(app, op_tx, pending_tx, trimmed).await;
    }
    // Anything else starting with '/' is a path, or prose that happens to
    // start with a slash: fall through to chat.

    // Attachment-free !cmd: run the shell command locally. Its output asks
    // to be saved into the conversation or skipped (`app::shell`, §9.18);
    // with an attachment, the full submission falls through
    // to chat so content is never discarded silently. We do NOT round-trip
    // an attachment-free command through the model. The user typed the command
    // themselves, so it is authorized by definition — no approval gate (a
    // `!cmd` is the user's own action, not a tool call the model proposed).
    // We still spawn it off the run loop so a slow command can't freeze the
    // UI.
    if images.is_empty() && text.trim().starts_with('!') {
        let cmd = expanded
            .trim()
            .strip_prefix('!')
            .unwrap_or_default()
            .to_string();
        // The session's folder, where its `bash` starts: the bundle's first
        // workspace root, which is the process's folder here. The process's
        // folder is only the fallback for a bundle with no root.
        let folder = app
            .settings
            .workspace_dirs
            .first()
            .cloned()
            .unwrap_or_else(|| PathBuf::from("."));
        let run = app.shell.start(cmd, folder, LOCAL_SHELL_TIMEOUT);
        spawn_local_shell(run, local_tx);
        return SlashAction::Continue;
    }

    // Saved `!cmd` runs go with this message, after its words: a card still
    // up counts as saved (sending is saving). Taken before the message is
    // echoed, so a run still unprinted lands above it.
    let mut images = images;
    images.extend(app.take_shell_parts());
    // Normal chat: echo the user input as its own block (lands in scrollback
    // immediately), then kick the agent. The model's response blocks will
    // stream into the viewport's active region from here on.
    let verb_len = crate::tui::typed::known_verb_len(app, &text);
    // Reserved before the turn starts: the agent answers only when idle.
    let session_id = app.session_for_turn(op_tx).await;
    app.start_turn(text.clone(), verb_len);
    if op_tx
        .send(AgentOp::Chat {
            session_id,
            text: expanded,
            images,
        })
        .await
        .is_err()
    {
        app.finish_stream();
        slash::error_msg(
            app,
            "Message could not be sent because the agent is unavailable.",
        );
    }
    SlashAction::Continue
}

/// Whether text is a slash command this frontend can dispatch. Shared with the
/// streaming queue classifier so unknown `/...` prompts and absolute paths are
/// never mistaken for commands.
pub(crate) fn is_known_slash_submission(app: &App, text: &str) -> bool {
    let trimmed = text.trim();
    let Some(rest) = trimmed.strip_prefix('/') else {
        return false;
    };
    let verb = rest.split_whitespace().next().unwrap_or("");
    slash::is_known_verb(app, verb)
}

/// Whether text is a `/verb` that is not a known command and cannot be a
/// path: no second `/` in the first token and nothing on disk by that name.
/// `/ls` is one (the user meant a command); `/Users/me/shot.png` and `/tmp`
/// are not (they are paths and belong to chat).
pub(crate) fn is_unknown_command_attempt(app: &App, text: &str) -> bool {
    let trimmed = text.trim();
    let Some(rest) = trimmed.strip_prefix('/') else {
        return false;
    };
    let verb = rest.split_whitespace().next().unwrap_or("");
    if verb.is_empty() || verb.contains('/') || slash::is_known_verb(app, verb) {
        return false;
    }
    !std::path::Path::new(trimmed.split_whitespace().next().unwrap_or(trimmed)).exists()
}

pub(crate) fn is_local_submission(app: &App, text: &str, has_images: bool) -> bool {
    let trimmed = text.trim_start();
    if trimmed.starts_with('!') {
        // Attachments are never silently discarded. As with slash-looking
        // text, an attached image makes the whole submission a model turn.
        return !has_images;
    }
    if has_images
        || !(is_known_slash_submission(app, trimmed) || is_unknown_command_attempt(app, trimmed))
    {
        return false;
    }
    let verb = trimmed
        .strip_prefix('/')
        .and_then(|rest| rest.split_whitespace().next())
        .unwrap_or("");
    // Native UI commands stay responsive during a turn. Agent commands and
    // connection-lifecycle panels wait in the FIFO because their work may be
    // deferred until idle or mutate resources used by the active turn.
    !slash::requires_idle(app, verb)
}

#[cfg(test)]
mod tests {
    use std::{path::Path, sync::Arc, time::Duration};

    use tokio::sync::mpsc;

    use super::*;
    use crate::panels::ActivePanel;

    fn test_app() -> App {
        App::new(
            Some(agent::ModelRef::new(
                agent::ProviderName::openai(),
                "test-model",
            )),
            Arc::new(agent::Config::default()),
            Arc::new(agent::Config::default()),
            None,
            Vec::new(),
        )
    }

    /// The block a run that finished ended as.
    fn finished(ended: Ended) -> TurnBlock {
        match ended {
            Ended::Finished(block, _) => block,
            Ended::Stopped(block, _) => panic!("stopped: {block:?}"),
        }
    }

    /// A run of `command` in `folder`, as the run loop starts it.
    fn started(
        runs: &mut agent::shell::Runs,
        command: String,
        folder: &Path,
        timeout: Duration,
    ) -> impl Future<Output = Option<Ended>> + Send + 'static {
        runs.start(command, folder.to_path_buf(), timeout)
    }

    fn delayed_marker_command(ready: &Path, completed: &Path) -> String {
        format!(
            "printf ready > '{}'; sleep 0.2; printf completed > '{}'",
            ready.display(),
            completed.display()
        )
    }

    async fn wait_for_file(path: &Path) {
        tokio::time::timeout(Duration::from_secs(2), async {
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

        handle_submit(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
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

        let action = handle_submit(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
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
        let (op_tx, mut op_rx) = crate::app::state::answering_agent(4);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        let image = Part::Image {
            media_type: "image/png".to_string(),
            data: "encoded".into(),
        };

        handle_submit(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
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
        let (op_tx, mut op_rx) = crate::app::state::answering_agent(4);
        let (local_tx, mut local_rx) = mpsc::unbounded_channel();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        let image = Part::Image {
            media_type: "image/png".to_string(),
            data: "encoded".into(),
        };

        handle_submit(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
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

        handle_submit(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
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
        assert!(!is_unknown_command_attempt(&app, "/tmp"));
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

        let action = handle_submit(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
            "!printf hi".to_string(),
            Vec::new(),
        )
        .await;

        assert_eq!(action, SlashAction::Continue);
        assert!(app.conversation.transcript.pending_blocks.is_empty());
        let block = tokio::time::timeout(Duration::from_secs(2), local_rx.recv())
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

        handle_submit(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
            "!pwd".to_string(),
            Vec::new(),
        )
        .await;

        let block = tokio::time::timeout(Duration::from_secs(2), local_rx.recv())
            .await
            .expect("local shell result timed out")
            .expect("local shell result channel closed");
        let wanted = folder.path().canonicalize().unwrap();
        let block = finished(block);
        assert!(
            matches!(
                &block,
                TurnBlock::ToolCall { result: Some(result), .. }
                    if result.contains(&wanted.to_string_lossy().into_owned())
            ),
            "{block:?}"
        );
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
        tokio::time::timeout(Duration::from_secs(2), task)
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
        let (op_tx, mut op_rx) = crate::app::state::answering_agent(4);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

        let action = handle_submit(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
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

    /// A saved `!cmd` run goes with the next message, as a text part after
    /// its words; the message bar shows only the words typed (§9.18).
    #[tokio::test]
    async fn a_saved_shell_run_goes_with_the_next_message() {
        let mut app = test_app();
        let (op_tx, mut op_rx) = crate::app::state::answering_agent(4);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        app.shell_run_finished(local_tool_block(
            crate::turn::step::LOCAL_RUN,
            serde_json::json!({ "value": "cargo test" }),
            ToolStatus::Error,
            "exit 101: 1 failed",
            Some(5),
        ));

        handle_submit(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
            "fix it".to_string(),
            Vec::new(),
        )
        .await;

        assert!(matches!(
            app.conversation.transcript.pending_blocks.last(),
            Some(TurnBlock::UserBar { text, .. }) if text == "fix it"
        ));
        let Some(AgentOp::Chat { text, images, .. }) = op_rx.recv().await else {
            panic!("a chat");
        };
        assert_eq!(text, "fix it");
        assert!(matches!(
            images.as_slice(),
            [Part::Text { content }] if content.contains("$ cargo test") && content.contains("1 failed")
        ));
        assert!(!app.shell.is_asking(), "sending is saving");
    }

    /// Every chat names its session. The first turn of a conversation
    /// reserves an id through the agent; later turns reuse it, and a
    /// cleared conversation reserves a new one.
    #[tokio::test]
    async fn chat_turns_name_one_reserved_session_until_cleared() {
        let mut app = test_app();
        let (op_tx, mut op_rx) = crate::app::state::answering_agent(4);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        let mut named = Vec::new();
        for text in ["first", "second"] {
            handle_submit(
                &mut app,
                &op_tx,
                &local_tx,
                &pending_tx,
                text.to_string(),
                Vec::new(),
            )
            .await;
            let Some(AgentOp::Chat { session_id, .. }) = op_rx.recv().await else {
                panic!("a chat op is sent");
            };
            named.push(session_id);
        }
        assert!(!named[0].is_empty(), "the first turn reserves an id");
        assert_eq!(named[0], named[1], "later turns reuse it");
        assert_eq!(app.session_id.as_deref(), Some(named[0].as_str()));

        app.finish_stream(); // the turn ends
        app.session_id = None; // what `/clear` and `SessionCleared` do
        handle_submit(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
            "after clear".to_string(),
            Vec::new(),
        )
        .await;
        let Some(AgentOp::Chat { session_id, .. }) = op_rx.recv().await else {
            panic!("a chat op is sent");
        };
        assert!(!session_id.is_empty());
        assert_ne!(session_id, named[0], "a cleared conversation gets a new id");
    }

    /// `/expand` opens the detail view on the last step (§9.15), exactly as
    /// `ctrl+o` does; it is a TUI action, so nothing is sent to the agent
    /// and no row is printed.
    #[tokio::test]
    async fn expand_opens_the_detail_view_on_the_last_step() {
        use crate::app::detail::tests::run;
        let mut app = test_app();
        app.conversation
            .transcript
            .pending_blocks
            .push(run("first", 3));
        app.conversation
            .transcript
            .pending_blocks
            .push(run("second", 2));
        let (op_tx, mut op_rx) = mpsc::channel(1);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

        let action = handle_submit(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
            "/expand".to_string(),
            Vec::new(),
        )
        .await;

        assert_eq!(action, SlashAction::Continue);
        let (content, count) = app.detail_content().expect("the view is open");
        assert_eq!((content.counter.as_str(), count), ("step 2 of 2", 2));
        assert_eq!(
            app.conversation.transcript.pending_blocks.len(),
            2,
            "nothing printed"
        );
        assert!(op_rx.try_recv().is_err(), "the agent is not asked");

        // `ctrl+o` opens the same view on the same step.
        app.detail = None;
        crate::events::keys::handle_key(
            &mut app,
            crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Char('o'),
                crossterm::event::KeyModifiers::CONTROL,
            ),
        );
        let (content, _) = app.detail_content().expect("ctrl+o opens it too");
        assert_eq!(content.counter, "step 2 of 2");
    }

    /// Mid-turn `/expand` runs at once, like `ctrl+o`: it is a local
    /// submission, never queued as a message for after the turn.
    #[tokio::test]
    async fn expand_mid_turn_opens_at_once() {
        use crate::app::detail::tests::run;
        let mut app = test_app();
        app.conversation
            .transcript
            .pending_blocks
            .push(run("cargo test", 4));
        app.start_stream();
        assert!(app.turn.is_streaming);
        assert!(is_local_submission(&app, "/expand", false));
        let (op_tx, mut op_rx) = mpsc::channel(1);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

        handle_submit(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
            "/expand".to_string(),
            Vec::new(),
        )
        .await;

        assert!(app.detail.is_some(), "opened while the turn runs");
        assert!(app.turn.pending_user_msgs.is_empty(), "not queued");
        assert!(app.turn.is_streaming, "the turn goes on");
        assert!(op_rx.try_recv().is_err());
    }

    /// With no step yet, `/expand` says so in a notice (§9.9), not a tool
    /// row, and opens nothing.
    #[tokio::test]
    async fn expand_with_no_step_is_a_notice() {
        let mut app = test_app();
        let (op_tx, _op_rx) = mpsc::channel(1);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

        handle_submit(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
            "/expand".to_string(),
            Vec::new(),
        )
        .await;

        assert!(app.detail.is_none());
        assert!(matches!(
            app.conversation.transcript.pending_blocks.as_slice(),
            [TurnBlock::System { text }] if text == "No step to open yet"
        ));
        let rows =
            crate::turn::render::block_to_lines(&app.conversation.transcript.pending_blocks[0], 80);
        let row: String = rows[0]
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        assert_eq!(row.trim(), "→ No step to open yet");
    }

    fn trace() -> String {
        (1..=20)
            .map(|n| format!("  at frame {n}\n"))
            .collect::<Vec<_>>()
            .concat()
    }

    /// Submit what `typed` says once its `{}` holds a pasted `trace`, as the
    /// run loop does: the chip in the text, the paste held by the composer.
    async fn submit_with_paste(
        app: &mut App,
        typed: &str,
        pasted: &str,
    ) -> (Option<AgentOp>, mpsc::UnboundedReceiver<Ended>) {
        app.paste_into_input(pasted);
        let chip = app.composer.input_buf.clone();
        app.composer.input_buf.clear();
        let text = typed.replace("{}", &chip);
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (local_tx, local_rx) = mpsc::unbounded_channel();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        app.session_id = Some("s-1".to_string());
        handle_submit(app, &op_tx, &local_tx, &pending_tx, text, Vec::new()).await;
        drop(op_tx);
        (op_rx.recv().await, local_rx)
    }

    #[tokio::test]
    async fn the_model_gets_the_pasted_text_and_the_transcript_keeps_the_chip() {
        let mut app = test_app();
        let pasted = trace();
        let (op, _local) = submit_with_paste(&mut app, "why does {} fail?", &pasted).await;
        assert!(matches!(
            op,
            Some(AgentOp::Chat { text, .. }) if text == format!("why does {pasted} fail?")
        ));
        let echoed =
            app.conversation
                .transcript
                .pending_blocks
                .iter()
                .find_map(|block| match block {
                    TurnBlock::UserBar { text, .. } => Some(text.clone()),
                    _ => None,
                });
        assert_eq!(
            echoed.as_deref(),
            Some("why does [Pasted text #1 · 20 lines] fail?")
        );
    }

    #[tokio::test]
    async fn a_paste_glued_to_a_slash_does_not_pick_the_command() {
        let mut app = test_app();
        app.paste_into_input(&format!("quit\n{}", trace()));
        let text = format!("/{}", app.composer.input_buf);
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

        let action =
            handle_submit(&mut app, &op_tx, &local_tx, &pending_tx, text, Vec::new()).await;

        assert!(!matches!(action, SlashAction::Quit), "the paste said quit");
        drop(op_tx);
        assert!(op_rx.recv().await.is_none(), "nothing was sent");
    }

    #[tokio::test]
    async fn a_pasted_slash_path_is_chat_not_a_command() {
        let mut app = test_app();
        let pasted = format!("/help\n{}", trace());
        let (op, _local) = submit_with_paste(&mut app, "{}", &pasted).await;
        assert!(matches!(
            op,
            Some(AgentOp::Chat { text, .. }) if text == pasted
        ));
    }

    #[tokio::test]
    async fn a_shell_command_runs_with_the_pasted_text() {
        let mut app = test_app();
        let pasted = format!("{}echo done", "true\n".repeat(5));
        let (op, mut local) = submit_with_paste(&mut app, "!{}", &pasted).await;
        assert!(op.is_none(), "a !cmd is not a model turn");
        let ran = local.recv().await.expect("the run's block");
        assert!(format!("{ran:?}").contains("done"), "{ran:?}");
    }

    /// Whether process `pid` is alive (`kill -0`).
    fn alive(pid: &str) -> bool {
        std::process::Command::new("kill")
            .args(["-0", pid])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    /// Poll until `file` holds a pid, and give it.
    async fn pid_in(file: &Path) -> String {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Ok(pid) = std::fs::read_to_string(file) {
                    if !pid.trim().is_empty() {
                        return pid.trim().to_string();
                    }
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the command never wrote its pid")
    }

    fn esc(app: &mut App) -> crate::events::keys::KeyAction {
        crate::events::keys::handle_key(
            app,
            crossterm::event::KeyEvent::from(crossterm::event::KeyCode::Esc),
        )
    }

    /// `esc` during a running `!cmd` stops it, between turns and during one
    /// (§6.2, §9.18): the shell and what it started are killed and the run
    /// ends as the stopped step, which asks nothing. During a turn the turn
    /// goes on, and only the next `esc` stops it.
    #[tokio::test]
    async fn esc_stops_a_running_command_and_then_the_turn() {
        use crate::events::keys::{escape_step, Escape, KeyAction};
        for turn_running in [false, true] {
            let folder = tempfile::tempdir().unwrap();
            let mut app = test_app();
            app.settings.workspace_dirs = Arc::from(vec![folder.path().to_path_buf()]);
            if turn_running {
                app.start_stream();
            }
            let (op_tx, _op_rx) = mpsc::channel(1);
            let (local_tx, mut local_rx) = mpsc::unbounded_channel();
            let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
            handle_submit(
                &mut app,
                &op_tx,
                &local_tx,
                &pending_tx,
                "!echo $$ > shell; sleep 30 & echo $! > child; wait".to_string(),
                Vec::new(),
            )
            .await;
            let shell = pid_in(&folder.path().join("shell")).await;
            let child = pid_in(&folder.path().join("child")).await;
            assert!(app.shell.is_running());
            assert_eq!(escape_step(&app), Escape::StopCommand);

            assert!(matches!(esc(&mut app), KeyAction::None), "the turn goes on");
            let ended = tokio::time::timeout(Duration::from_secs(10), local_rx.recv())
                .await
                .expect("a stopped run ends")
                .expect("the channel is open");
            assert!(matches!(ended, Ended::Stopped(..)), "{ended:?}");
            app.shell_run_ended(ended);
            assert!(!app.shell.is_running());
            assert!(!app.shell.is_asking(), "a stopped run asks nothing");
            let printed = &app.conversation.transcript.pending_blocks;
            if turn_running {
                assert!(printed.is_empty(), "it waits for the turn to end");
                app.turn.is_streaming = false;
                app.print_saved_shell_runs();
            }
            let printed = &app.conversation.transcript.pending_blocks;
            assert!(
                matches!(
                    printed.as_slice(),
                    [TurnBlock::ToolCall { result: Some(result), .. }]
                        if agent::present::is_unfinished_step(result)
                ),
                "{printed:?}"
            );
            tokio::time::timeout(Duration::from_secs(10), async {
                while alive(&shell) || alive(&child) {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("the shell or its child outlived the stop");

            if turn_running {
                app.turn.is_streaming = true;
                assert_eq!(escape_step(&app), Escape::Stop);
                assert!(matches!(esc(&mut app), KeyAction::Cancel));
            }
        }
    }
}
