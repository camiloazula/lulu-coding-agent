//! What the loop draws after each kind of wake today's seams reach: a key, an
//! agent event, a background operation's notice and a pending reply, each
//! followed by the loop's `flush_and_draw`. The live area is read back from
//! the frame the terminal painted; what settled is read from the bytes
//! written above it.

use std::sync::Arc;

use agent::{AgentErrorSource, AgentEvent};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;

use super::super::agent_events::apply_agent_event;
use super::super::key_action::{settle_operation, OperationNotice};
use super::super::key_events::{press_key, KeyAction};
use super::super::pending_reply::{settle_pending_reply, PendingReplyEvent};
use crate::app::App;
use crate::events::senders::LoopSenders;
use crate::runtime::terminal::{tests::CaptureBackend, InlineTerminal};

/// An 80×30 terminal with the inline viewport on its last row, as the loop
/// starts it.
pub(super) fn terminal() -> InlineTerminal<CaptureBackend> {
    let mut terminal = InlineTerminal::with_options(CaptureBackend::new(80, 30)).unwrap();
    terminal.set_viewport_area(Rect::new(0, 29, 80, 1));
    terminal
}

pub(super) fn app() -> App {
    App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    )
}

/// The rows of the frame last painted, trailing spaces dropped.
pub(super) fn frame(terminal: &InlineTerminal<CaptureBackend>) -> Vec<String> {
    let buffer = terminal.last_frame();
    let area = buffer.area;
    (area.top()..area.bottom())
        .map(|y| {
            (area.left()..area.right())
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect()
}

/// The idle prompt, as the first frame draws it: the input box, its rule and
/// the status row.
pub(super) const IDLE: [&str; 5] = [
    "╭──────────────────────────────────────────────────────────────────────────────╮",
    "│ ❯  Ask Lulu anything                                                         │",
    "├──────────────────────────────────────────────────────────────────────────────┤",
    "│ ϟ Auto   openai ! │ test   ✻ Low                                ? keys  ○ 0% │",
    "╰──────────────────────────────────────────────────────────────────────────────╯",
];

/// The idle prompt after a row was printed above it: one blank row between.
fn idle_under_a_row() -> Vec<&'static str> {
    let mut rows = vec![""];
    rows.extend(IDLE);
    rows
}

/// `flush_and_draw` once, then the frame it painted.
fn draw(terminal: &mut InlineTerminal<CaptureBackend>, app: &mut App) -> Vec<String> {
    super::super::flush_and_draw(terminal, app).unwrap();
    frame(terminal)
}

#[test]
fn the_first_frame_is_the_idle_prompt() {
    let (mut terminal, mut app) = (terminal(), app());
    assert_eq!(draw(&mut terminal, &mut app), IDLE);
}

#[test]
fn a_key_is_drawn_in_the_input_and_returns_no_action() {
    let (mut terminal, mut app) = (terminal(), app());
    draw(&mut terminal, &mut app);
    for ch in "hi".chars() {
        let action = press_key(&mut app, KeyEvent::from(KeyCode::Char(ch)));
        assert!(matches!(action, KeyAction::None), "{action:?}");
    }
    // Typed text takes the `? keys` hint off the status row.
    let mut expected = IDLE;
    expected[1] =
        "│ ❯ hi                                                                         │";
    expected[3] =
        "│ ϟ Auto   openai ! │ test   ✻ Low                                        ○ 0% │";
    assert_eq!(draw(&mut terminal, &mut app), expected);
    assert!(app.conversation.transcript.transcript_cells.is_empty());
}

#[tokio::test]
async fn an_agent_error_is_printed_above_the_prompt() {
    let (mut terminal, mut app) = (terminal(), app());
    draw(&mut terminal, &mut app);
    let mark = terminal.backend().written().len();
    apply_agent_event(
        &mut app,
        AgentEvent::Error {
            message: "provider unavailable".to_string(),
            source: AgentErrorSource::Run,
        },
    )
    .await;
    assert_eq!(draw(&mut terminal, &mut app), idle_under_a_row());
    let written = terminal.backend().written()[mark..].to_string();
    let title = written.find("The turn failed").expect("the error's title");
    let words = written.find("Provider unavailable.").expect("its words");
    assert!(title < words, "{written:?}");
    assert_eq!(app.conversation.transcript.transcript_cells.len(), 1);
}

#[test]
fn a_notice_and_a_failure_are_printed_above_the_prompt() {
    let (mut terminal, mut app) = (terminal(), app());
    draw(&mut terminal, &mut app);
    let mark = terminal.backend().written().len();
    settle_operation(&mut app, OperationNotice::Done("Reloaded.".to_string()));
    settle_operation(&mut app, OperationNotice::Failed("No server.".to_string()));
    assert_eq!(draw(&mut terminal, &mut app), idle_under_a_row());
    let written = terminal.backend().written()[mark..].to_string();
    let done = written.find("Reloaded.").expect("the notice is printed");
    let failed = written.find("No server.").expect("the failure is printed");
    assert!(done < failed, "in the order they settled: {written:?}");
    assert_eq!(app.conversation.transcript.transcript_cells.len(), 2);
}

#[tokio::test]
async fn a_pending_reply_is_printed_above_the_prompt() {
    let (mut terminal, mut app) = (terminal(), app());
    draw(&mut terminal, &mut app);
    let mark = terminal.backend().written().len();
    let (op_tx, mut op_rx) = tokio::sync::mpsc::channel(1);
    let (pending_tx, mut pending_rx) = tokio::sync::mpsc::unbounded_channel();
    let said = agent::server_keys::KeyNotice {
        text: "Key saved.".to_string(),
        failed: false,
    };
    settle_pending_reply(
        &mut app,
        PendingReplyEvent::server_keys(Some(said)),
        &LoopSenders::for_test(&op_tx, &pending_tx),
    )
    .await;
    assert_eq!(draw(&mut terminal, &mut app), idle_under_a_row());
    let written = terminal.backend().written()[mark..].to_string();
    assert!(written.contains("Key saved."), "{written:?}");
    assert!(op_rx.try_recv().is_err(), "nothing asked of the agent");
    assert!(pending_rx.try_recv().is_err(), "no reply awaited");
}

/// A frame drawn twice in a row writes nothing the second time, whatever
/// woke the loop: the draw changes nothing it then reads.
#[tokio::test]
async fn each_wake_draws_a_frame_once() {
    let (mut terminal, mut app) = (terminal(), app());
    draw(&mut terminal, &mut app);
    press_key(&mut app, KeyEvent::from(KeyCode::Char('x')));
    settle_operation(&mut app, OperationNotice::Done("Reloaded.".to_string()));
    apply_agent_event(
        &mut app,
        AgentEvent::Error {
            message: "boom".to_string(),
            source: AgentErrorSource::Run,
        },
    )
    .await;
    let first = draw(&mut terminal, &mut app);
    let written = terminal.backend().written().len();
    assert_eq!(draw(&mut terminal, &mut app), first);
    assert_eq!(terminal.backend().written().len(), written);
}

/// The detail view after the screen was resized between two frames: fitted
/// to the screen the frame covers, it draws what drawing it straight onto a
/// buffer of that size draws.
#[test]
fn the_detail_view_fits_the_screen_it_is_drawn_on_after_a_resize() {
    use crate::app::detail_view::tests::run;

    let (mut terminal, mut app) = (terminal(), app());
    for (name, lines) in [("first", 3), ("second", 40)] {
        app.conversation
            .transcript
            .pending_blocks
            .push(run(name, lines));
    }
    draw(&mut terminal, &mut app);
    press_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('o'), crossterm::event::KeyModifiers::CONTROL),
    );
    draw(&mut terminal, &mut app);
    assert!(terminal.in_alternate_screen());

    terminal.backend_mut().resize(100, 12);
    let drawn = draw(&mut terminal, &mut app);
    let screen = app.detail.as_ref().map(|view| view.screen);
    assert_eq!(screen, Some((100, 12)));

    let mut buffer = ratatui::buffer::Buffer::empty(Rect::new(0, 0, 100, 12));
    crate::tui::tests::draw_detail(
        &mut app,
        &mut crate::runtime::terminal::Frame::for_test(&mut buffer),
    );
    let straight: Vec<String> = (0..12)
        .map(|y| {
            (0..100)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect();
    assert_eq!(drawn, straight);
}
