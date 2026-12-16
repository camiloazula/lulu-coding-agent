//! Sessions and workspaces (`app.md` §13), headless: the Empty session and
//! Approval boards with the sidebar of two workspaces, what each session's
//! state shows, switching, a question or a finished turn in a session that is
//! not in front announced, and its Allow once and Deny reaching that session's
//! agent (a stand-in for it, and then the real one: two sessions in two
//! workspaces running a turn each at once against a loopback fake model).
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use crate::Settle as _;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent::capabilities_core::SessionMemory;
use agent::{AgentEvent, AgentOp, ApprovalAnswer};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, App, AppContext as _, Entity, HeadlessAppContext, Window, WindowHandle};
use lulu_app::bridge::Bridge;
use lulu_app::facts::Facts;
use lulu_app::notify::{NoticeReason, Record, Recorder};
use lulu_app::sessions::SessionRow;
use lulu_app::settings::Saver;
use lulu_app::views::{Env, Link, SessionView, Shell};
use lulu_app::window_state::WindowState;
use serde_json::json;

use super::boards::{capture, has, value_of, Beat};
use super::cards::{beats_to_the_question, click, press, render, wait_for, SHELL_RS};
use super::live::LiveWindow;

#[path = "sessions/background.rs"]
mod background;
#[path = "sessions/empty_and_approval.rs"]
mod empty_and_approval;
#[path = "sessions/two_workspaces.rs"]
mod two_workspaces;
pub(crate) use background::*;
pub(crate) use empty_and_approval::*;
pub(crate) use two_workspaces::*;

/// An empty folder named `name` in the boards' temporary directory.
pub(crate) fn folder(name: &str) -> PathBuf {
    super::golden::emptied(&super::golden::scratch().join(name))
}

/// Where [`folder`] makes the folder `name`, for what is handed a folder the
/// scenario made and must not empty it again.
pub(crate) fn folder_dir(name: &str) -> PathBuf {
    super::golden::scratch().join(name)
}

fn facts() -> Facts {
    let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
    Facts::new(agent::Config::default(), Some(model))
}

/// The moment the boards' saved sessions are read at: the clock a held
/// window would show, so the days and the words below do not move.
pub(crate) fn board_now() -> chrono::DateTime<chrono::Utc> {
    lulu_app::clock::Clock::Still.now_utc()
}

/// How long before [`board_now`] a scripted row's words say it was used:
/// `now`, `5m ago`, `2h ago`, `yesterday` and `3d ago`.
fn ago(when: &str) -> chrono::Duration {
    let when = when.trim();
    if when == "yesterday" {
        return chrono::Duration::hours(26);
    }
    let figure = |suffix: &str| {
        when.strip_suffix(suffix)
            .and_then(|figure| figure.parse::<i64>().ok())
    };
    if let Some(minutes) = figure("m ago") {
        chrono::Duration::minutes(minutes)
    } else if let Some(hours) = figure("h ago") {
        chrono::Duration::hours(hours)
    } else if let Some(days) = figure("d ago") {
        chrono::Duration::days(days)
    } else {
        chrono::Duration::zero()
    }
}

/// Saved sessions as the memory capability lists them (an id, a title and a
/// time saved) read by the app's own code ([`lulu_app::sessions::rows`]): the
/// words and the group of days come from the timestamp, as in the window.
pub(crate) fn saved(list: &[(&str, &str, &str)]) -> Vec<SessionRow> {
    let now = board_now();
    let metas = list
        .iter()
        .map(|(id, title, when)| agent::capabilities_core::SessionMeta {
            id: (*id).to_string(),
            timestamp: (now - ago(when)).to_rfc3339(),
            model: String::new(),
            cwd: String::new(),
            turns: 1,
            title: Some((*title).to_string()),
            archived: false,
            pinned: None,
        })
        .collect();
    lulu_app::sessions::rows(metas, now, lulu_app::clock::Zone::Utc)
}

/// A scripted session in `path`, saved as `id`, on a still clock.
pub(crate) fn session(
    window: &mut Window,
    cx: &mut App,
    path: &Path,
    id: Option<&str>,
    link: Option<Link>,
) -> Entity<SessionView> {
    cx.new(|cx| {
        let mut session_view =
            SessionView::new(link, None, facts(), path.to_path_buf(), window, cx);
        session_view.hold_clock_still();
        session_view.set_sessions(Vec::new(), id.map(str::to_string));
        session_view
    })
}

/// The question the second workspace's board session asks.
pub(crate) fn bridge_question(approval_id: u64) -> Vec<AgentEvent> {
    vec![
        super::boards::run("c9", "cargo test -p coco-mcp"),
        AgentEvent::ApprovalRequest {
            approval_id,
            tool_name: "bash".to_string(),
            label: agent::capabilities_core::tool_label(
                "bash",
                &json!({"command": "cargo test -p coco-mcp"}),
            ),
            args: json!({"command": "cargo test -p coco-mcp"}),
            call_id: "c9".to_string(),
            session_rule: Some("cargo test".to_string()),
            findings: Vec::new(),
        },
    ]
}

/// A window of scripted sessions over a [`Shell`] with the boards' two
/// workspaces in its sidebar.
pub(crate) struct Rig {
    pub(crate) handle: WindowHandle<Root>,
    pub(crate) shell: Entity<Shell>,
    pub(crate) sessions: Vec<Entity<SessionView>>,
    pub(crate) record: Rc<RefCell<Record>>,
}

/// Open a window `width` wide over the sessions `wire` makes, listed under the
/// boards' two workspaces, with `front` in front.
pub(crate) fn rig(
    cx: &mut HeadlessAppContext,
    width: f32,
    front: usize,
    active: bool,
    real: Option<Env>,
    wire: impl FnOnce(&mut Window, &mut App) -> Vec<Entity<SessionView>>,
) -> Rig {
    let recorder = Recorder::default();
    let record = Rc::clone(&recorder.0);
    // The scenario asked for its folders before it asked for the window; they
    // are only named here (a scenario that made no coco folder names a path
    // that may not exist).
    let (lulu, coco) = (super::boards::repo_dir(), folder_dir("coco-mcp-inspector"));
    let mut out = None;
    let handle = cx
        .open_window(size(px(width), px(900.)), |window, cx| {
            let sessions = wire(window, cx);
            let scripted = real.is_none();
            let env = real;
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(env, WindowState::default(), window, cx);
                // The lists a real window reads are as old as they are.
                if scripted {
                    shell.hold_clock_still();
                }
                shell.set_poster(Box::new(recorder));
                if scripted {
                    shell.set_saved(
                        &lulu,
                        saved(&[
                            ("s-run", "Shell card says esc skip", "just now"),
                            ("s-1", "Chips take syn_* colours", "yesterday"),
                            ("s-2", "Long paste as a chip", "2d ago"),
                        ]),
                        Some("main".to_string()),
                    );
                    shell.set_saved(
                        &coco,
                        saved(&[
                            ("s-bridge", "Refactor the bridge", "1h ago"),
                            ("s-3", "Headless screenshot flows", "3d ago"),
                        ]),
                        Some("bridge-rewrite".to_string()),
                    );
                }
                for (at, session_view) in sessions.iter().enumerate() {
                    // A session in a worktree is listed under its workspace.
                    let folder = session_view.read(cx).folder().to_path_buf();
                    let path =
                        agent::worktree::of_cwd(&folder).map_or(folder, |(workspace, _)| workspace);
                    if at == 0 && !scripted {
                        shell.adopt_first(session_view.clone(), path, window, cx);
                    } else {
                        shell.adopt(session_view.clone(), path, window, cx);
                    }
                }
                shell.switch_to(front, window, cx);
                shell
            });
            out = Some((shell.clone(), sessions));
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    let (shell, sessions) = out.unwrap();
    cx.update(|cx| {
        lulu_app::keymap::bind(cx);
        shell.update(cx, |shell, cx| shell.set_active(active, cx));
    });
    render(cx, handle);
    Rig {
        handle,
        shell,
        sessions,
        record,
    }
}

impl Rig {
    /// Play `events` into session `at`.
    pub(crate) fn play(&self, cx: &mut HeadlessAppContext, at: usize, events: Vec<AgentEvent>) {
        cx.update(|cx| {
            self.sessions[at].update(cx, |session_view, cx| session_view.apply_events(events, cx));
        });
        render(cx, self.handle);
    }

    pub(crate) fn begin(&self, cx: &mut HeadlessAppContext, at: usize, prompt: &str) {
        cx.update(|cx| {
            self.sessions[at].update(cx, |session_view, cx| session_view.begin_turn(prompt, cx));
        });
        render(cx, self.handle);
    }

    pub(crate) fn front(&self, cx: &mut HeadlessAppContext) -> usize {
        cx.update(|cx| self.shell.read(cx).sessions().front_index())
    }

    /// The row at `at` of the Needs you section: its title and its meta.
    pub(crate) fn needs_row(&self, cx: &mut HeadlessAppContext, at: usize) -> (String, String) {
        let label = cx
            .update_window(self.handle.into(), |_, window, _| {
                window
                    .try_find(("needs-session", at))
                    .and_then(|found| found.label().map(ToString::to_string))
            })
            .unwrap()
            .unwrap_or_default();
        (label, value_of(cx, self.handle, ("needs-session", at)))
    }

    /// The workspace the row at `at` of Needs you names: the text of its label,
    /// empty where the row draws none (the rail).
    pub(crate) fn needs_workspace(&self, cx: &mut HeadlessAppContext, at: usize) -> String {
        cx.update_window(self.handle.into(), |_, window, _| {
            window
                .try_find(("needs-workspace", at))
                .and_then(|found| found.label().map(ToString::to_string))
        })
        .unwrap()
        .unwrap_or_default()
    }

    pub(crate) fn row(&self, cx: &mut HeadlessAppContext, at: usize) -> (String, String) {
        let label = cx
            .update_window(self.handle.into(), |_, window, _| {
                window
                    .try_find(("session", at))
                    .and_then(|found| found.label().map(ToString::to_string))
            })
            .unwrap()
            .unwrap_or_default();
        (label, value_of(cx, self.handle, ("session", at)))
    }
}

impl Rig {
    fn shell_announced(&self, cx: &mut HeadlessAppContext) -> Vec<lulu_app::notify::Notification> {
        cx.update(|cx| {
            self.shell
                .read(cx)
                .announcements()
                .announced()
                .into_iter()
                .cloned()
                .collect()
        })
    }
}

// -- two workspaces, live ---------------------------------------------------------

/// What the fake model does with a chat request of this test, if it is this
/// test's: wait before it answers (so two turns overlap), or write a note
/// first (so the permission capability asks). The default is the usual
/// answer.
pub(crate) fn scripted(body: &str) -> (Duration, Option<String>) {
    let Ok(request) = serde_json::from_str::<serde_json::Value>(body) else {
        return (Duration::ZERO, None);
    };
    let messages = request["messages"].as_array().cloned().unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|message| message["role"] == "user")
        .and_then(|message| message["content"].as_str())
        .unwrap_or_default()
        .to_string();
    if last_user.contains("stuck answer") {
        // Longer than any test waits: a turn that is running until it is
        // stopped.
        return (Duration::from_mins(2), None);
    }
    if last_user.contains("slow answer") {
        return (Duration::from_millis(1500), None);
    }
    let answered = messages
        .iter()
        .filter(|message| message["role"] == "tool")
        .count();
    if last_user.contains("edit a note") && answered == 0 {
        // A file each time: a write over one needs it read first.
        let file = if last_user.contains("once more") {
            "second-note.txt"
        } else if last_user.contains("a third time") {
            "third-note.txt"
        } else {
            "note.txt"
        };
        return (Duration::ZERO, Some(write_note(file)));
    }
    (Duration::ZERO, None)
}

/// The model asks for a file to be written.
fn write_note(path: &str) -> String {
    let call = json!({
        "index": 0,
        "id": "call_note",
        "type": "function",
        "function": {
            "name": "write",
            "arguments": json!({"path": path, "content": "from the second workspace\n"})
                .to_string(),
        },
    });
    let chunk = |delta: serde_json::Value, finish: serde_json::Value| {
        json!({
            "id": "c",
            "object": "chat.completion.chunk",
            "model": "fake",
            "choices": [{"index": 0, "delta": delta, "finish_reason": finish}],
        })
    };
    let mut end = chunk(json!({}), json!("tool_calls"));
    end["usage"] = json!({"prompt_tokens": 0, "completion_tokens": 30, "total_tokens": 30});
    [chunk(json!({"tool_calls": [call]}), json!(null)), end]
        .into_iter()
        .map(|event| format!("data: {event}\n\n"))
        .chain(["data: [DONE]\n\n".to_string()])
        .collect()
}

/// Type `text` into the session in front and send it.
pub(crate) fn say(cx: &mut HeadlessAppContext, handle: gpui_kit::AnyWindowHandle, text: &str) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.input(text, cx);
        window.render_frame(cx);
        window.click("send", cx);
        window.render_frame(cx);
    })
    .unwrap();
}
