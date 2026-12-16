//! The running line over the content (`docs/design/app.md` §7, §11): its
//! three boards on a held clock (a running turn's still line, a question
//! waiting with the pane open beside, a failed turn under Trace), where it
//! lies and how wide it is, and what it costs: it alone asks for frames, and
//! only while a turn runs in front of the active window on a moving clock.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::path::Path;
use std::time::{Duration, Instant};

use agent::{AgentErrorSource, AgentEvent};
use gpui_kit::component::{Root, TITLE_BAR_HEIGHT};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::facts::Facts;
use lulu_app::scene::{self, Prop, Scene};
use lulu_app::views::run_line::{RunLineLook, HEIGHT};
use lulu_app::views::{CentreColumn, SessionView, Shell, Tab};

use super::boards::{capture, play, read, read_end, repo, text, thought, wait, Beat};
use super::cards::{approval, SHELL_RS};
use crate::Settle as _;

#[path = "run_line/drawn.rs"]
mod drawn;
#[path = "run_line/frames.rs"]
mod frames;
pub(crate) use drawn::*;
pub(crate) use frames::*;

/// A window `width` wide over one scripted session with `rows` in its
/// sidebar, its clock held still or not.
fn window(
    cx: &mut HeadlessAppContext,
    width: f32,
    still: bool,
    rows: Vec<lulu_app::sessions::SessionRow>,
) -> (WindowHandle<Root>, Entity<SessionView>, Entity<Shell>) {
    let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
    let facts = Facts::new(agent::Config::default(), Some(model));
    let folder = repo();
    let mut made = None;
    let handle = cx
        .open_window(size(px(width), px(900.)), |window, cx| {
            let workspace = cx.new(|cx| {
                let mut session_view = SessionView::new(None, None, facts, folder, window, cx);
                if still {
                    session_view.hold_clock_still();
                }
                session_view.set_sessions(rows, Some("s-0".to_string()));
                session_view
            });
            let shell = Shell::over(workspace.clone(), window, cx);
            if still {
                shell.update(cx, |shell, _| shell.hold_clock_still());
            }
            made = Some((workspace, shell.clone()));
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    let (session_view, shell) = made.unwrap();
    (handle, session_view, shell)
}

fn render(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
}

/// What the line drew last, and where it lies.
fn line(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    shell: &Entity<Shell>,
) -> (RunLineLook, gpui_kit::Bounds<gpui_kit::Pixels>) {
    let look = cx.update(|cx| shell.read(cx).views().run_line().read(cx).shown());
    let bounds = cx
        .update_window(handle.into(), |_, window, _| {
            window.find("run-line").bounds()
        })
        .unwrap();
    (look, bounds)
}

/// A few reads of the turn that runs.
fn reading() -> Vec<Beat> {
    vec![
        Beat::Events(vec![thought("The reducer folds events into blocks.")]),
        wait(1_200),
        Beat::Events(vec![read("c1", "sdk/agent/src/turn/activity.rs")]),
        wait(20),
        Beat::Events(vec![read_end("c1", 120)]),
        Beat::Events(vec![read(
            "c2",
            "clients/cli/src/runtime/terminal/progress_bar.rs",
        )]),
        wait(4_000),
    ]
}
