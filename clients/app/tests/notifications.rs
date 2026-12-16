//! The system's notification, end to end but for the system itself: the
//! window posts through [`System`] (gpui's `show_system_notification`), gpui's
//! test platform stands in for Notification Center and delivers a press the way
//! the real delegate does, and the window's own response callback, the tag's
//! parse and the permission op carry it to the agent.
//!
//! What this cannot reach is macOS's: the permission prompt, the banner and its
//! buttons, and whether a bundle is let post at all (CONTRIBUTING.md, "The app
//! bundle", has the script a person runs for those).

#![expect(clippy::unwrap_used, reason = "a test fails by panicking")]
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent::{AgentEvent, AgentOp, ApprovalAnswer};
use gpui::{AppContext as _, SystemNotificationResponse, TestAppContext};
use lulu_app::bridge::Bridge;
use lulu_app::facts::Facts;
use lulu_app::notify::{self, Action, NoticeReason};
use lulu_app::settings::Saver;
use lulu_app::views::{Link, SessionView, Shell};
use lulu_app::window_state::WindowState;
use serde_json::json;

/// What the stand-in agent heard: the approvals it was answered.
type Heard = Arc<Mutex<Vec<(u64, ApprovalAnswer)>>>;

/// A link to a stand-in agent that writes down the approval answers.
fn stand_in(bridge: &Bridge, dir: &Path) -> (Link, Heard) {
    let (op_tx, mut op_rx) = tokio::sync::mpsc::channel::<AgentOp>(64);
    let heard = Heard::default();
    let log = Arc::clone(&heard);
    drop(bridge.run(async move {
        while let Some(op) = op_rx.recv().await {
            match op {
                AgentOp::ReserveSessionId { reply, .. } => {
                    let _ = reply.send(Ok("s-new".to_string()));
                }
                AgentOp::ApprovalResponse {
                    approval_id,
                    answer,
                } => log.lock().unwrap().push((approval_id, answer)),
                _ => {}
            }
        }
    }));
    let saver = Arc::new(Saver::new(
        agent::Config::default(),
        agent::Config::default(),
        agent::config_writer::ConfigWriter::new(dir.join("config.yaml")),
    ));
    let memory = capability_memory::MemoryCapability::with_file_backend(dir.join("sessions"));
    let link = Link {
        bridge: bridge.clone(),
        op_tx,
        memory: memory.session_memory(),
        saver,
    };
    (link, heard)
}

fn question(approval_id: u64) -> Vec<AgentEvent> {
    vec![AgentEvent::ApprovalRequest {
        approval_id,
        tool_name: "bash".to_string(),
        label: agent::capabilities_core::tool_label(
            "bash",
            &json!({"command": "echo bundle-check"}),
        ),
        args: json!({"command": "echo bundle-check"}),
        call_id: "c1".to_string(),
        session_rule: Some("echo".to_string()),
        findings: Vec::new(),
    }]
}

fn facts() -> Facts {
    let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
    Facts::new(agent::Config::default(), Some(model))
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(5), "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// `run_until_parked` with what the stand-in agent's runtime sent the window
/// delivered on this thread (`lulu_app::bridge::settle`).
fn settle(cx: &TestAppContext) {
    lulu_app::bridge::settle(|| cx.run_until_parked());
}

#[gpui::test]
fn a_notification_button_answers_the_question_it_names_and_no_other(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let bridge = Bridge::new().unwrap();
    let (link, heard) = stand_in(&bridge, dir.path());
    // Without an identity the test platform delivers nothing, as the real one
    // does for a process that is not in a bundle.
    cx.update(|cx| {
        gpui_kit::init(cx);
        lulu_app::theme::install(cx);
    });
    cx.update(|cx| cx.set_app_identity("io.github.camiloazula.lulu", "Lulu"));

    let folder = dir.path().to_path_buf();
    let mut sessions = Vec::new();
    let window = cx.add_window(|window, cx| {
        let mut shell = Shell::new(None, WindowState::default(), window, cx);
        for link in [None, Some(link)] {
            let session_view =
                cx.new(|cx| SessionView::new(link, None, facts(), folder.clone(), window, cx));
            shell.adopt(session_view.clone(), folder.clone(), window, cx);
            sessions.push(session_view);
        }
        shell.switch_to(0, window, cx);
        shell
    });
    let shell = window.root(cx).unwrap();
    // The window is behind: a question is the system's, not a card.
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(false, cx)));

    cx.update(|cx| {
        sessions[1].update(cx, |session_view, cx| {
            session_view.begin_turn("run it", cx);
            session_view.apply_events(question(5), cx);
        });
    });
    settle(cx);

    let shown = cx.shown_system_notifications();
    assert_eq!(shown.len(), 1, "{shown:?}");
    let tag = shown[0].tag.to_string();
    assert_eq!(
        tag,
        notify::tag(2, NoticeReason::Question { approval_id: 5 })
    );
    assert!(shown[0].body.contains("echo bundle-check"), "{shown:?}");
    let buttons: Vec<_> = shown[0].actions.iter().map(|a| a.id.to_string()).collect();
    assert_eq!(buttons, [Action::AllowOnce.id(), Action::Deny.id()]);

    // A press on a banner an earlier launch left (same session, same approval
    // id, another launch's mark) answers nothing.
    let stale = tag
        .split_once('-')
        .map(|(_, rest)| format!("0-{rest}"))
        .unwrap();
    cx.simulate_system_notification_response(SystemNotificationResponse {
        tag: stale.into(),
        action_id: Some(Action::AllowOnce.id().into()),
    });
    settle(cx);
    std::thread::sleep(Duration::from_millis(150));
    assert!(heard.lock().unwrap().is_empty(), "a stale banner answered");

    // The press on Allow once answers that question.
    cx.simulate_system_notification_response(SystemNotificationResponse {
        tag: tag.into(),
        action_id: Some(Action::AllowOnce.id().into()),
    });
    settle(cx);
    wait_until("the agent to hear Allow once", || {
        !heard.lock().unwrap().is_empty()
    });
    assert_eq!(*heard.lock().unwrap(), [(5, ApprovalAnswer::AllowOnce)]);
    assert!(
        cx.delivered_system_notifications().is_empty(),
        "taken back once answered"
    );
}
