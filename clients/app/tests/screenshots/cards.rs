//! The Approval and States boards (`app.md` §11, §9.10, §9.11, §9.17,
//! §9.18), headless, from scripted sessions; and what the cards do: a
//! question answered through the permission capability's op, a denied edit
//! settled as `Denied by you`, a saved `!cmd` going with the next message as
//! the TUI sends it, an aside kept or dismissed, the esc ladder in the spec's
//! order, and the buttons after a problem.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use crate::Settle as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::theme::Part as Ink;
use agent::turn::Block;
use agent::{AgentErrorSource, AgentEvent, AgentOp, ApprovalAnswer, IncompleteReason, Part};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::bridge::Bridge;
use lulu_app::facts::Facts;
use lulu_app::settings::Saver;
use lulu_app::theme::Role;
use lulu_app::views::{Link, SessionView};
use serde_json::json;

use super::boards::{
    capture, edit, has, open, play, read, read_end, repo, rows_of, session_in, text, value_of,
    wait, Beat, KEYS_BEFORE,
};

#[path = "cards/answers.rs"]
mod answers;
#[path = "cards/approval_and_states.rs"]
mod approval_and_states;
#[path = "cards/controls.rs"]
mod controls;
use answers::{
    a_held_call_is_a_notice_not_a_failure, answers_reach_the_agent,
    shell_runs_go_with_the_next_message, the_aside_is_kept_or_dismissed,
};
pub(crate) use approval_and_states::*;
pub(crate) use controls::*;

/// The file the Approval board's edit is about, relative to the workspace.
pub(crate) const SHELL_RS: &str = "clients/cli/src/tui/shell.rs";

/// Longest anything may take before it counts as hung.
const DEADLINE: Duration = Duration::from_secs(30);

/// The call the permission capability would ask about: the edit of the
/// board, its session rule the one the capability itself would name.
pub(crate) fn approval(id: u64, call: &str) -> AgentEvent {
    let args = json!({
        "path": SHELL_RS,
        "old_str": "hint(\"esc\", \"leave out\")",
        "new_str": "hint(\"esc\", \"skip\")",
    });
    let session_rule = agent::capabilities_core::SessionRule::for_call("edit", &args)
        .map(|rule| rule.words().to_string());
    AgentEvent::ApprovalRequest {
        approval_id: id,
        tool_name: "edit".to_string(),
        label: agent::capabilities_core::tool_label("edit", &args),
        args,
        call_id: call.to_string(),
        session_rule,
        findings: Vec::new(),
    }
}

/// The board's third turn up to the edit it asks about.
pub(crate) fn beats_to_the_question() -> Vec<Beat> {
    vec![
        Beat::Events(vec![super::boards::thought(
            "The card says leave out where the rule says skip. ",
        )]),
        wait(3_000),
        Beat::Events(vec![read("c1", SHELL_RS)]),
        wait(10),
        Beat::Events(vec![read_end("c1", 212)]),
        Beat::Events(vec![read("c2", "clients/cli/src/tui/keys_row.rs")]),
        wait(10),
        Beat::Events(vec![read_end("c2", 41)]),
        Beat::Events(vec![read("c3", "docs/design/tui.md")]),
        wait(11),
        Beat::Events(vec![read_end("c3", 900)]),
        Beat::Events(vec![edit("c4", SHELL_RS), approval(7, "c4")]),
    ]
}

pub(crate) fn render(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
}

fn label_of(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) -> Option<String> {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, _| {
        window
            .try_find(id)
            .and_then(|found| found.label().map(ToString::to_string))
    })
    .unwrap()
}

pub(crate) fn press(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, key: &str) {
    cx.update_window(handle.into(), |_, window, cx| window.press(key, cx))
        .unwrap();
    render(cx, handle);
}

pub(crate) fn click(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(id, cx);
        window.render_frame(cx);
    })
    .unwrap();
    render(cx, handle);
}

/// A click on the element `id` with `keys` held: the support's `click` sends
/// none, so the press and the release are sent here with them.
pub(crate) fn click_holding(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
    keys: gpui_kit::Modifiers,
) {
    use gpui_kit::{InputEvent as _, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent};
    let id = id.into();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let position = window.find(id).bounds().center();
        window.dispatch_event(
            MouseMoveEvent {
                position,
                pressed_button: None,
                modifiers: keys,
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
        window.dispatch_event(
            MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers: keys,
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
        window.dispatch_event(
            MouseUpEvent {
                button: MouseButton::Left,
                position,
                modifiers: keys,
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
    })
    .unwrap();
    render(cx, handle);
}

/// `⌘`-click.
pub(crate) fn cmd_click(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) {
    click_holding(cx, handle, id, gpui_kit::Modifiers::command());
}

/// `⇧`-click.
pub(crate) fn shift_click(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) {
    click_holding(cx, handle, id, gpui_kit::Modifiers::shift());
}

/// Keep rendering and running what is parked until `ready`.
pub(crate) fn wait_for(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    what: &str,
    mut ready: impl FnMut(&mut HeadlessAppContext) -> bool,
) {
    let started = Instant::now();
    while !ready(cx) {
        std::thread::sleep(Duration::from_millis(15));
        cx.settle();
        render(cx, handle);
        assert!(started.elapsed() < DEADLINE, "timed out waiting for {what}");
    }
}

// -- answers reach the agent --------------------------------------------------

/// A part, as it is written.
fn parts(part: &Part) -> String {
    format!("{part:?}")
}

/// What the stand-in agent saw.
#[derive(Debug, Clone, PartialEq)]
enum Seen {
    /// The parts as they are written, since a part has no equality.
    Chat {
        text: String,
        images: Vec<String>,
    },
    Answer(u64, ApprovalAnswer),
    Cancel,
    /// The stop a deny sends after its answer.
    CancelDenied,
    Retry,
    Compact,
}

/// A window linked to a stand-in for the agent: it answers the session
/// reservation and the compaction and writes down everything else.
struct Linked {
    handle: WindowHandle<Root>,
    session_view: Entity<SessionView>,
    seen: Arc<Mutex<Vec<Seen>>>,
    _bridge: Bridge,
    _dir: tempfile::TempDir,
}

fn linked(cx: &mut HeadlessAppContext, workspace: PathBuf) -> Linked {
    let dir = tempfile::tempdir().unwrap();
    let bridge = Bridge::new().unwrap();
    let (op_tx, mut op_rx) = tokio::sync::mpsc::channel::<AgentOp>(64);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    drop(bridge.run(async move {
        while let Some(op) = op_rx.recv().await {
            let note = match op {
                AgentOp::ReserveSessionId { reply, .. } => {
                    let _ = reply.send(Ok("s-1".to_string()));
                    continue;
                }
                AgentOp::Chat { text, images, .. } => Seen::Chat {
                    text,
                    images: images.iter().map(parts).collect(),
                },
                AgentOp::ApprovalResponse {
                    approval_id,
                    answer,
                } => Seen::Answer(approval_id, answer),
                AgentOp::Compact { reply, .. } => {
                    let _ = reply.send(Ok((42, 6)));
                    Seen::Compact
                }
                AgentOp::Cancel => Seen::Cancel,
                AgentOp::CancelDenied => Seen::CancelDenied,
                AgentOp::Retry { .. } => Seen::Retry,
                _ => continue,
            };
            log.lock().unwrap().push(note);
        }
    }));
    let memory =
        capability_memory::MemoryCapability::with_file_backend(dir.path().join("sessions"));
    let link = Link {
        bridge: bridge.clone(),
        op_tx,
        memory: memory.session_memory(),
        saver: Arc::new(Saver::new(
            agent::Config::default(),
            agent::Config::default(),
            agent::config_writer::ConfigWriter::new(dir.path().join("config.yaml")),
        )),
    };
    let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
    let facts = Facts::new(agent::Config::default(), Some(model));
    let mut entity = None;
    let handle = cx
        .open_window(size(px(1100.), px(900.)), |window, cx| {
            let session_view = cx.new(|cx| {
                let mut session_view =
                    SessionView::new(Some(link), None, facts, workspace, window, cx);
                session_view.hold_clock_still();
                session_view
            });
            entity = Some(session_view.clone());
            let shell = lulu_app::views::Shell::over(session_view, window, cx);
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    render(cx, handle);
    Linked {
        handle,
        session_view: entity.unwrap(),
        seen,
        _bridge: bridge,
        _dir: dir,
    }
}

impl Linked {
    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    fn apply(&self, cx: &mut HeadlessAppContext, events: Vec<AgentEvent>) {
        cx.update(|cx| {
            self.session_view
                .update(cx, |session_view, cx| session_view.apply_events(events, cx));
        });
        render(cx, self.handle);
    }

    fn begin(&self, cx: &mut HeadlessAppContext, prompt: &str) {
        cx.update(|cx| {
            self.session_view
                .update(cx, |session_view, cx| session_view.begin_turn(prompt, cx));
        });
        render(cx, self.handle);
    }

    /// Wait until the stand-in has seen `count` things.
    fn wait_for_seen(&self, cx: &mut HeadlessAppContext, count: usize) -> Vec<Seen> {
        let handle = self.handle;
        wait_for(cx, handle, "the agent to be told", |_| {
            self.seen.lock().unwrap().len() >= count
        });
        self.seen()
    }

    /// The reducer's blocks of every turn, after each message.
    fn blocks(&self, cx: &mut HeadlessAppContext) -> Vec<Block> {
        cx.update(|cx| {
            self.session_view
                .read(cx)
                .conversation
                .turns()
                .iter()
                .flat_map(|turn| turn.blocks.iter().map(|block| (*block).clone()))
                .collect()
        })
    }
}

// -- problems --------------------------------------------------------------

fn stalled(spent: bool) -> AgentEvent {
    AgentEvent::TurnIncomplete {
        ending: agent::TurnIncomplete {
            reason: IncompleteReason::MaxTokens,
            promised: String::new(),
            recovery_spent: spent,
        },
    }
}

pub(crate) fn run(context: impl Fn() -> HeadlessAppContext) {
    answers_reach_the_agent(context());
    a_held_call_is_a_notice_not_a_failure(context());
    the_composers_stop_ends_a_running_turn_in_both_views(context());
    shell_runs_go_with_the_next_message(context());
    a_shell_command_runs_in_the_sessions_own_folder(context());
    stop_stops_a_running_command(context());
    the_aside_is_kept_or_dismissed(context());
    esc_walks_the_ladder(context());
    the_keyboard_is_never_the_questions_while_something_is_open(context());
    a_question_never_takes_the_keyboard_from_a_sheet(context());
    a_question_outside_a_turn_and_the_pane(context());
    problem_buttons_do_what_the_tui_offers(context());
}
