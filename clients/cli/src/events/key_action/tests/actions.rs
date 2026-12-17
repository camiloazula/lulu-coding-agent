//! Each key action through `dispatch_key_action`, on a capture backend: the
//! ops it sends, the rows it leaves, what else of `App` it changes, and
//! whether it tells the loop to stop. `CopyStep` is left out: it writes the
//! real clipboard. Each `Confirm` is the run loop's work for a confirmed
//! question, pinned by the tests of what it confirms.

use std::ops::ControlFlow;

use ratatui::layout::Rect;

use super::*;
use crate::events::key_events::KeyAction;
use crate::events::senders::LoopSenders;
use crate::runtime::terminal::{tests::CaptureBackend, InlineTerminal};
use crate::turn::TurnBlock;

/// What one action did.
struct Dispatched {
    flow: ControlFlow<()>,
    /// The ops sent, each by its variant's name.
    ops: Vec<String>,
    /// Notices and `!cmd` ends sent to the loop.
    notices: usize,
    terminal: InlineTerminal<CaptureBackend>,
}

/// `action` dispatched on `app`, with the agent's session already known (so
/// a turn reserves none) and the terminal drawn once.
async fn dispatch(app: &mut App, action: KeyAction) -> Dispatched {
    let mut terminal = InlineTerminal::with_options(CaptureBackend::new(80, 30)).unwrap();
    terminal.set_viewport_area(Rect::new(0, 25, 80, 5));
    let (op_tx, mut op_rx) = mpsc::channel(16);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let (notice_tx, mut notice_rx) = mpsc::unbounded_channel();
    let (local_tx, mut local_rx) = mpsc::unbounded_channel();
    let senders = LoopSenders::for_test(&op_tx, &pending_tx)
        .with_local(&local_tx)
        .with_notice(&notice_tx);
    let flow = dispatch_key_action(app, &senders, &mut terminal, action)
        .await
        .unwrap();
    let mut ops = Vec::new();
    while let Ok(op) = op_rx.try_recv() {
        let name = format!("{op:?}");
        let end = name.find([' ', '{', '(']).unwrap_or(name.len());
        ops.push(name[..end].to_string());
    }
    let mut notices = 0;
    while notice_rx.try_recv().is_ok() || local_rx.try_recv().is_ok() {
        notices += 1;
    }
    Dispatched {
        flow,
        ops,
        notices,
        terminal,
    }
}

fn session_app() -> App {
    let mut app = app();
    app.session_id = Some("s".to_string());
    app
}

/// The rows left in the transcript: a notice's words, or `✗` and an error's.
fn rows(app: &App) -> Vec<String> {
    app.conversation
        .transcript
        .pending_blocks
        .iter()
        .filter_map(|block| match block {
            TurnBlock::System { text } => Some(text.clone()),
            TurnBlock::Error { text } => Some(format!("✗ {text}")),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn none_does_nothing() {
    let mut app = session_app();
    let done = dispatch(&mut app, KeyAction::None).await;
    assert_eq!(done.flow, ControlFlow::Continue(()));
    assert!(done.ops.is_empty() && done.notices == 0);
    assert!(rows(&app).is_empty());
}

#[tokio::test]
async fn quit_asks_the_agent_to_shut_down_and_stops_the_loop() {
    let mut app = session_app();
    let done = dispatch(&mut app, KeyAction::Quit).await;
    assert_eq!(done.flow, ControlFlow::Break(()));
    assert_eq!(done.ops, ["Shutdown"]);
}

#[tokio::test]
async fn cancel_stops_the_turn_or_else_the_wait() {
    let mut app = session_app();
    let done = dispatch(&mut app, KeyAction::Cancel).await;
    assert_eq!(done.flow, ControlFlow::Continue(()));
    assert_eq!(done.ops, ["Cancel"]);

    let mut app = session_app();
    app.begin_agent_reply(PendingAgentReplyKind::ModelChange)
        .unwrap();
    let done = dispatch(&mut app, KeyAction::Cancel).await;
    assert!(done.ops.is_empty(), "the operation runs on");
    assert_eq!(
        rows(&app),
        ["Stopped waiting for model change; the operation is still running."]
    );
}

#[tokio::test]
async fn a_submit_runs_queues_or_is_refused() {
    let mut app = session_app();
    let done = dispatch(&mut app, KeyAction::Submit("hello".to_string())).await;
    assert_eq!(done.flow, ControlFlow::Continue(()));
    assert_eq!(done.ops, ["Chat"]);
    assert!(app.turn.is_streaming);

    let done = dispatch(&mut app, KeyAction::Submit("next".to_string())).await;
    assert!(done.ops.is_empty());
    let queued: Vec<&str> = app
        .turn
        .pending_user_msgs
        .iter()
        .map(|message| message.text.as_str())
        .collect();
    assert_eq!(queued, ["next"]);

    let mut app = session_app();
    app.begin_agent_reply(PendingAgentReplyKind::ModelChange)
        .unwrap();
    let done = dispatch(&mut app, KeyAction::Submit("hello".to_string())).await;
    assert!(done.ops.is_empty());
    assert_eq!(
        rows(&app),
        ["Still waiting for model change; cannot start a new turn yet."]
    );
}

#[tokio::test]
async fn a_submitted_quit_stops_the_loop_and_a_clear_wipes_the_screen() {
    let mut app = session_app();
    let done = dispatch(&mut app, KeyAction::Submit("/quit".to_string())).await;
    assert_eq!(done.flow, ControlFlow::Break(()));
    assert_eq!(done.ops, ["Shutdown"]);

    let mut app = session_app();
    let done = dispatch(&mut app, KeyAction::ClearScreen).await;
    assert_eq!(done.flow, ControlFlow::Continue(()));
    assert!(done.ops.is_empty());
    assert_eq!(done.terminal.viewport_area().y, 0, "anchored at the top");
    assert!(done.terminal.backend().written().contains("\x1b[2J"));
}

#[tokio::test]
async fn cycling_the_permissions_tells_the_agent_and_says_so() {
    let mut app = session_app();
    let before = app.permission_mode();
    let done = dispatch(&mut app, KeyAction::CyclePermissions).await;
    assert_eq!(done.flow, ControlFlow::Continue(()));
    assert_eq!(
        done.ops.first().map(String::as_str),
        Some("SetSessionSetting")
    );
    assert_ne!(app.permission_mode(), before);
}

#[tokio::test]
async fn a_notice_is_a_row_and_a_failed_one_an_error() {
    let mut app = session_app();
    for (text, failed) in [("Saved.", false), ("Not saved.", true)] {
        let done = dispatch(
            &mut app,
            KeyAction::Notice {
                text: text.to_string(),
                failed,
            },
        )
        .await;
        assert!(done.ops.is_empty());
    }
    assert_eq!(rows(&app), ["Saved.", "✗ Not saved."]);
}

#[tokio::test]
async fn a_panel_action_runs_its_operation() {
    let mut app = session_app();
    app.start_turn("hello".to_string(), None);
    let done = dispatch(&mut app, KeyAction::Panel(PanelAction::McpDisconnect)).await;
    assert_eq!(done.flow, ControlFlow::Continue(()));
    assert!(done.ops.is_empty() && done.notices == 0, "refused mid-turn");
    assert_eq!(
        rows(&app),
        [agent::present::finish_turn_first(
            "disconnecting MCP servers"
        )]
    );
}

#[tokio::test]
async fn an_approval_answer_is_sent_and_a_deny_stops_the_turn() {
    let mut app = session_app();
    let done = dispatch(
        &mut app,
        KeyAction::RespondApproval {
            approval_id: 3,
            answer: agent::ApprovalAnswer::Deny,
        },
    )
    .await;
    assert_eq!(done.flow, ControlFlow::Continue(()));
    assert_eq!(done.ops, ["ApprovalResponse", "CancelDenied"]);
}

#[tokio::test]
async fn the_palette_opens_on_everything() {
    let mut app = session_app();
    assert!(!app.panel.is_open());
    let done = dispatch(&mut app, KeyAction::OpenPalette).await;
    assert_eq!(done.flow, ControlFlow::Continue(()));
    assert!(done.ops.is_empty());
    assert!(app.panel.is_open());
}
