//! The pins of the session's view: its tick, what it asks of your
//! attention, the messages that wait behind a turn, the pane and the trace.
//! Each opens the view alone in a window of gpui's test platform
//! ([`session_of`]), on Linux as on macOS, and reads state, never bounds.

mod attention;
mod outbox;
mod pane;
mod ticker;
mod trace;

use std::sync::Arc;
use std::time::Duration;

use agent::{AgentEvent, AgentOp};
use gpui::{TestAppContext, WindowHandle};
use serde_json::json;

use super::{Link, Workspace};
use crate::bridge::Bridge;
use crate::facts::Facts;

/// A session's view in a window of its own.
pub(super) struct Session {
    pub(super) window: WindowHandle<Workspace>,
    /// What the view sends its agent, unread: held so that a send lands.
    pub(super) ops: Option<tokio::sync::mpsc::Receiver<AgentOp>>,
    /// Where its link's memory and config are; gone with the window.
    _home: tempfile::TempDir,
}

/// How the clock of a session in [`session_of`] runs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Time {
    /// Held still, as a board's.
    Held,
    /// The wall's: a turn ticks.
    Moving,
}

/// Run the window until it is parked, with what the runtime sent it
/// delivered (`bridge::settle`).
pub(super) fn settle(cx: &TestAppContext) {
    crate::bridge::settle(|| cx.run_until_parked());
}

/// A link to an agent that hears and never answers: the ops wait in the
/// receiver that comes back.
fn silent_link(home: &std::path::Path) -> (Link, tokio::sync::mpsc::Receiver<AgentOp>) {
    let (op_tx, op_rx) = tokio::sync::mpsc::channel::<AgentOp>(64);
    let saver = Arc::new(crate::settings::Saver::new(
        agent::Config::default(),
        agent::Config::default(),
        agent::config_writer::ConfigWriter::new(home.join("config.yaml")),
    ));
    let memory = capability_memory::MemoryCapability::with_file_backend(home.join("sessions"));
    let link = Link {
        bridge: Bridge::new().unwrap(),
        op_tx,
        memory: memory.handle(),
        saver,
    };
    (link, op_rx)
}

/// A session's view alone in a window, on a clock that runs as `time` says,
/// with a link to an agent that never answers when `linked`.
pub(super) fn session_of(cx: &mut TestAppContext, time: Time, linked: bool) -> Session {
    let home = tempfile::tempdir().unwrap();
    let folder = home.path().to_path_buf();
    let (link, ops) = if linked {
        let (link, ops) = silent_link(home.path());
        (Some(link), Some(ops))
    } else {
        (None, None)
    };
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::install(cx);
    });
    let window = cx.add_window(|window, cx| {
        let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
        let facts = Facts::new(agent::Config::default(), Some(model));
        let mut ws = Workspace::new(link, None, facts, folder, window, cx);
        if time == Time::Held {
            ws.hold_clock_still();
        }
        ws
    });
    settle(cx);
    Session {
        window,
        ops,
        _home: home,
    }
}

impl Session {
    /// Act on the view, and let the window settle.
    pub(super) fn update<R>(
        &self,
        cx: &mut TestAppContext,
        act: impl FnOnce(&mut Workspace, &mut gpui::Window, &mut gpui::Context<Workspace>) -> R,
    ) -> R {
        let result = self.window.update(cx, act).unwrap();
        settle(cx);
        result
    }

    /// Read the view.
    pub(super) fn read<R>(
        &self,
        cx: &mut TestAppContext,
        look: impl FnOnce(&Workspace, &gpui::App) -> R,
    ) -> R {
        self.window.update(cx, |ws, _, cx| look(ws, cx)).unwrap()
    }

    /// Apply the agent's `events`.
    pub(super) fn apply(&self, cx: &mut TestAppContext, events: Vec<AgentEvent>) {
        self.update(cx, |ws, _, cx| ws.apply_events(events, cx));
    }

    /// Let `by` pass on the test platform's clock.
    pub(super) fn wait(cx: &mut TestAppContext, by: Duration) {
        cx.executor().advance_clock(by);
        settle(cx);
    }
}

/// A question about a `bash` call.
pub(super) fn question(approval_id: u64) -> AgentEvent {
    AgentEvent::ApprovalRequest {
        approval_id,
        tool_name: "bash".to_string(),
        label: agent::capabilities_core::tool_label("bash", &json!({"command": "cargo test"})),
        args: json!({"command": "cargo test"}),
        call_id: "c1".to_string(),
        session_rule: None,
        findings: Vec::new(),
    }
}
