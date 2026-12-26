//! The loop's body, a wake at a time: `answer_next_wake` on a capture
//! backend, fed through plain channels in place of the terminal's reader
//! thread. A key then its frame; a key taken before an agent event that
//! came first (the bias); a paste; a burst of resizes; the tick; the
//! agent's channel closing; a queued message sent once the turn ends; a
//! typed `/quit`.

use std::ops::ControlFlow;

use agent::{AgentErrorSource, AgentEvent, AgentOp};
use crossterm::event::{KeyCode, KeyEvent};
use tokio::sync::mpsc;

use super::super::senders::LoopSenders;
use super::super::wakes::{WakeFeed, Wakes};
use super::super::{answer_next_wake, on_key};
use super::loop_frames::{app, frame, terminal, IDLE};
use crate::app::{App, PendingMsg};
use crate::runtime::terminal::{tests::CaptureBackend, InlineTerminal};

/// A loop's state between wakes, as `run_loop` keeps it.
struct Stepper {
    terminal: InlineTerminal<CaptureBackend>,
    app: App,
    wakes: Wakes,
    senders: LoopSenders,
    feed: WakeFeed,
    event_tx: Option<mpsc::Sender<AgentEvent>>,
    event_rx: mpsc::Receiver<AgentEvent>,
    agent_events_open: bool,
    ops: mpsc::Receiver<AgentOp>,
}

impl Stepper {
    /// The loop after its first frame, on a session the agent already named.
    fn new() -> Self {
        let (op_tx, ops) = mpsc::channel(16);
        let (wakes, senders, feed) = Wakes::plain(&op_tx);
        let (event_tx, event_rx) = mpsc::channel(16);
        let mut terminal = terminal();
        let mut app = app();
        app.session_id = Some("s".to_string());
        super::super::flush_and_draw(&mut terminal, &mut app).unwrap();
        Self {
            terminal,
            app,
            wakes,
            senders,
            feed,
            event_tx: Some(event_tx),
            event_rx,
            agent_events_open: true,
            ops,
        }
    }

    async fn step(&mut self) -> ControlFlow<()> {
        answer_next_wake(
            &mut self.terminal,
            &mut self.app,
            &mut self.wakes,
            &self.senders,
            &mut self.event_rx,
            &mut self.agent_events_open,
        )
        .await
        .unwrap()
    }

    fn key(&self, code: KeyCode) {
        self.feed.keys.send(KeyEvent::from(code)).unwrap();
    }

    async fn agent(&self, event: AgentEvent) {
        let events = self.event_tx.as_ref().expect("the agent is there");
        events.send(event).await.unwrap();
    }

    /// The ops sent so far, by variant.
    fn ops(&mut self) -> Vec<String> {
        let mut ops = Vec::new();
        while let Ok(op) = self.ops.try_recv() {
            let name = format!("{op:?}");
            let end = name.find([' ', '{', '(']).unwrap_or(name.len());
            ops.push(name[..end].to_string());
        }
        ops
    }

    fn printed(&self) -> usize {
        self.app.conversation.transcript.transcript_cells.len()
    }
}

fn failure(words: &str) -> AgentEvent {
    AgentEvent::Error {
        message: words.to_string(),
        source: AgentErrorSource::Run,
    }
}

#[tokio::test]
async fn a_key_wakes_the_loop_and_its_frame_is_drawn() {
    let mut stepper = Stepper::new();
    assert_eq!(frame(&stepper.terminal), IDLE);
    stepper.key(KeyCode::Char('h'));
    assert_eq!(stepper.step().await, ControlFlow::Continue(()));
    assert!(frame(&stepper.terminal)[1].starts_with("│ ❯ h "));
    assert!(stepper.ops().is_empty());
}

#[tokio::test]
async fn a_key_is_answered_before_an_agent_event_that_came_first() {
    let mut stepper = Stepper::new();
    stepper.agent(failure("provider unavailable")).await;
    stepper.key(KeyCode::Char('x'));
    assert_eq!(stepper.step().await, ControlFlow::Continue(()));
    assert_eq!(stepper.app.composer.input_buf, "x");
    assert_eq!(stepper.printed(), 0, "the agent's event waits");
    assert_eq!(stepper.step().await, ControlFlow::Continue(()));
    assert_eq!(stepper.printed(), 1, "then it is printed");
}

#[tokio::test(start_paused = true)]
async fn an_idle_loop_wakes_on_its_tick() {
    let mut stepper = Stepper::new();
    let start = tokio::time::Instant::now();
    assert_eq!(stepper.step().await, ControlFlow::Continue(()));
    assert_eq!(start.elapsed(), std::time::Duration::from_millis(500));
    assert_eq!(frame(&stepper.terminal), IDLE);
}

#[tokio::test(start_paused = true)]
async fn the_agent_gone_is_settled_once_and_its_channel_read_no_more() {
    let mut stepper = Stepper::new();
    stepper.event_tx = None;
    assert_eq!(stepper.step().await, ControlFlow::Continue(()));
    assert!(!stepper.agent_events_open);
    let printed = stepper.printed();
    assert_eq!(printed, 1, "the agent's end is said");
    let start = tokio::time::Instant::now();
    assert_eq!(stepper.step().await, ControlFlow::Continue(()));
    assert_eq!(
        start.elapsed(),
        std::time::Duration::from_millis(500),
        "the tick, not the closed channel, wakes it"
    );
    assert_eq!(stepper.printed(), printed);
}

#[tokio::test]
async fn a_queued_message_is_sent_after_the_wake_that_ends_the_turn() {
    let mut stepper = Stepper::new();
    stepper.app.start_turn("first".to_string(), None);
    stepper.app.turn.pending_user_msgs.push_back(PendingMsg {
        text: "next".to_string(),
        images: Vec::new(),
    });
    stepper.agent(failure("boom")).await;
    assert_eq!(stepper.step().await, ControlFlow::Continue(()));
    assert_eq!(stepper.ops(), ["Chat"]);
    assert!(stepper.app.turn.pending_user_msgs.is_empty());
    assert!(stepper.app.turn.is_streaming, "the queued message's turn");
}

/// A typed `/quit`: the loop stops, and nothing follows the key's handler.
/// The handler itself is run on a twin, so what it writes (Terminal.app's
/// prompt-mark repaint, read from `TERM_PROGRAM`) is the same on both sides.
#[tokio::test]
async fn a_typed_quit_stops_the_loop_with_nothing_drawn_after() {
    let (mut stepper, mut twin) = (Stepper::new(), Stepper::new());
    for ch in "/quit".chars() {
        for one in [&mut stepper, &mut twin] {
            one.key(KeyCode::Char(ch));
            assert_eq!(one.step().await, ControlFlow::Continue(()));
        }
    }
    let written = stepper.terminal.backend().written().len();
    let twin_written = twin.terminal.backend().written().len();
    stepper.key(KeyCode::Enter);
    assert_eq!(stepper.step().await, ControlFlow::Break(()));
    let enter = KeyEvent::from(KeyCode::Enter);
    let handled = on_key(&mut twin.terminal, &mut twin.app, &twin.senders, enter);
    assert_eq!(handled.await.unwrap(), ControlFlow::Break(()));
    assert_eq!(stepper.ops(), ["Shutdown"]);
    assert_eq!(twin.ops(), ["Shutdown"]);
    assert_eq!(
        stepper.terminal.backend().written()[written..],
        twin.terminal.backend().written()[twin_written..],
        "the handler's bytes, and nothing after them"
    );
}

#[tokio::test]
async fn a_paste_lands_in_the_input_whole() {
    let mut stepper = Stepper::new();
    stepper.feed.pastes.send("two\nlines".to_string()).unwrap();
    assert_eq!(stepper.step().await, ControlFlow::Continue(()));
    assert_eq!(stepper.app.composer.input_buf, "two\nlines");
}

#[tokio::test]
async fn a_burst_of_resizes_is_one_wake() {
    let mut stepper = Stepper::new();
    for _ in 0..3 {
        stepper.feed.resizes.send(()).unwrap();
    }
    assert_eq!(stepper.step().await, ControlFlow::Continue(()));
    assert!(stepper.wakes.resizes.try_recv().is_err(), "all drained");
}

/// A trust is answered only by a key pressed once its card is on the screen:
/// a `y` written in one go with the command is dropped.
#[tokio::test(start_paused = true)]
async fn what_was_typed_before_a_trust_card_does_not_answer_it() {
    use crate::panels::plugins::testing::fixtures::{scratch_home, three_plugins};
    use lulu_sdk::capabilities::plugins::PluginsConfigExt as _;

    // The command reads lulu's home, and a yes writes there.
    scratch_home();
    let workspace = tempfile::tempdir().unwrap();
    let config = std::sync::Arc::new(three_plugins(workspace.path()));
    let mut stepper = Stepper::new();
    stepper.app = App::new_with_workspace_dirs(
        Some("openai:test".parse().unwrap()),
        config.clone(),
        config,
        None,
        Vec::new(),
        std::sync::Arc::from(vec![workspace.path().to_path_buf()]),
    );
    let pinned = |stepper: &Stepper| stepper.app.settings.config.plugins_trusted_pins().len();
    let before = pinned(&stepper);

    let typed = "/plugins trust shell-guard";
    for ch in typed.chars() {
        stepper.key(KeyCode::Char(ch));
    }
    stepper.key(KeyCode::Enter);
    stepper.key(KeyCode::Char('y'));
    stepper.key(KeyCode::Char('y'));
    // The command's keys and its `enter`, which puts the card up.
    for _ in 0..=typed.len() {
        assert_eq!(stepper.step().await, ControlFlow::Continue(()));
    }
    assert!(stepper.app.shows_trust_card());
    // Nothing typed ahead is left: the loop next wakes on its tick.
    assert_eq!(stepper.step().await, ControlFlow::Continue(()));
    assert!(stepper.app.shows_trust_card());
    assert_eq!(pinned(&stepper), before);

    stepper.key(KeyCode::Char('y'));
    assert_eq!(stepper.step().await, ControlFlow::Continue(()));
    assert!(!stepper.app.shows_trust_card());
    assert_eq!(pinned(&stepper), before + 1);
}
