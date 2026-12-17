//! Submit tests of a saved shell run, the reserved session, expand, a paste, and esc on a command.

use super::*;
use crate::events::senders::LoopSenders;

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

    submit_input(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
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
        submit_input(
            &mut app,
            &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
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
    submit_input(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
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
    use crate::app::detail_view::tests::run;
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

    let action = submit_input(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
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
    crate::events::key_events::press_key(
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
    use crate::app::detail_view::tests::run;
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

    submit_input(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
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

    submit_input(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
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
    submit_input(
        app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        text,
        Vec::new(),
    )
    .await;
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
    let echoed = app
        .conversation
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

    let action = submit_input(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        text,
        Vec::new(),
    )
    .await;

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

fn esc(app: &mut App) -> crate::events::key_events::KeyAction {
    crate::events::key_events::press_key(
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
    use crate::events::key_events::{escape_step, Escape, KeyAction};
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
        submit_input(
            &mut app,
            &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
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
