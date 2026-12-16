//! What the app keeps between launches (`app.md` §6, §7), through the state
//! file: the review pane's width, whether it was open and on which tab. A
//! first launch leaves the state in a file of a temporary home; a second app,
//! a fresh context over the same file, comes up as it was left. The Settings
//! sheet keeps no size of its own, and a file an earlier build wrote with one
//! still loads.

use crate::Settle as _;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::Root;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::bridge::Bridge;
use lulu_app::notify::Recorder;
use lulu_app::settings::Saver;
use lulu_app::views::settings::{self, Show};
use lulu_app::views::{Env, SessionView, Shell, Tab};
use lulu_app::window_state::{WindowState, FILE};

use super::sessions::session;

/// A window over a shell with one scripted session in `folder`, which has
/// been given what `state` says was kept. `env` is the shell's, if it is to
/// write.
pub(crate) fn launch(
    cx: &mut HeadlessAppContext,
    env: Option<Env>,
    state: WindowState,
    folder: &Path,
) -> (WindowHandle<Root>, Entity<Shell>, Entity<SessionView>) {
    let mut out = None;
    let handle = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let session_view = session(window, cx, folder, None, None);
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(env, state, window, cx);
                shell.set_poster(Box::new(Recorder::default()));
                shell.adopt(session_view.clone(), folder.to_path_buf(), window, cx);
                shell
            });
            out = Some((shell.clone(), session_view));
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    let (shell, session_view) = out.unwrap();
    (handle, shell, session_view)
}

fn wait_until(cx: &mut HeadlessAppContext, what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "waited ten seconds for {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
        cx.settle();
    }
}

/// The pane's width, whether it was open and on which tab are in the file
/// after a launch, and come back in the next. Settings is a sheet over the
/// window, so there is no size of its own to keep.
pub(crate) fn what_was_left_comes_back(context: impl Fn() -> HeadlessAppContext) {
    let home = tempfile::tempdir().unwrap();
    let state_path = home.path().join(FILE);
    let folder = super::sessions::folder("kept-state");

    // The first launch: nothing is kept yet. The pane is opened on Changes
    // and made wider, and Settings is opened over the window.
    {
        let mut cx = context();
        let bridge = Bridge::new().unwrap();
        let memory = Arc::new(capability_memory::MemoryCapability::with_file_backend(
            home.path().join("sessions"),
        ));
        let saver = Arc::new(Saver::new(
            agent::Config::default(),
            agent::Config::default(),
            agent::config_writer::ConfigWriter::new(home.path().join("config.yaml")),
        ));
        let fleet = lulu_app::fleet::Fleet::new(
            Arc::clone(&memory),
            capability_mcp::McpCapability::shared(),
            Arc::clone(&saver),
            agent::StorageDirs::at(home.path()),
            &folder,
        );
        let env = Env {
            fleet,
            bridge,
            memory: memory.session_memory(),
            saver,
            state_path: Some(state_path.clone()),
        };
        let first = WindowState::load(&state_path);
        assert_eq!(first, WindowState::default(), "nothing kept yet");
        let (handle, shell, session_view) = launch(&mut cx, Some(env), first, &folder);
        cx.update(|cx| {
            assert!(!session_view.read(cx).pane_open(), "the pane starts closed");
        });
        cx.update_window(handle.into(), |_, window, cx| {
            session_view.update(cx, |session_view, cx| {
                session_view.set_pane_width(600., cx);
                session_view.open_pane(Tab::Changes, window, cx);
            });
        })
        .unwrap();
        // The sidebar's edge is dragged to 300 px.
        super::sidebar::drag_edge(&mut cx, handle, "sidebar-edge", 300., 1);
        let dir = tempfile::tempdir().unwrap();
        let (backend, _) = super::settings::backend(&agent::Config::default(), dir.path());
        cx.update(|cx| {
            settings::open_with(backend, Show::default(), cx).expect("Settings opens");
        });
        // The shell keeps the state a moment after a change; the test asks for it
        // at once.
        cx.update(|cx| shell.update(cx, Shell::keep_now));
        wait_until(&mut cx, "the state to be written", || {
            WindowState::load(&state_path).pane_open
        });
        let kept = WindowState::load(&state_path);
        assert_eq!(kept.pane_width, Some(600.));
        assert_eq!(kept.sidebar_width, Some(300.));
        assert_eq!(kept.pane_tab, Tab::Changes);
        let text = std::fs::read_to_string(&state_path).unwrap();
        assert!(
            !text.contains("settings_size"),
            "the sheet keeps no size: {text}"
        );
    }

    // The next launch reads the file: the pane comes back open on Changes at
    // its width.
    let mut cx = context();
    let kept = WindowState::load(&state_path);
    let (handle, shell, session_view) = launch(&mut cx, None, kept, &folder);
    cx.update(|cx| {
        let session_view = session_view.read(cx);
        assert!(session_view.pane_open(), "the pane was open");
        assert_eq!(
            session_view.pane_tab(),
            Tab::Changes,
            "on the tab it was on"
        );
        assert!(
            (session_view.pane_width() - 600.).abs() < 0.5,
            "at the width it had"
        );
    });
    cx.update(|cx| {
        let width = shell.read(cx).dock().width();
        assert!(
            (width - 300.).abs() < 0.5,
            "the sidebar at the width it was left: {width}"
        );
    });
    // Only the first session of a launch gets it back: one that comes later
    // starts closed.
    let later = {
        let mut made = None;
        cx.update_window(handle.into(), |_, window, cx| {
            let later = session(window, cx, &folder, None, None);
            shell.update(cx, |shell, cx| {
                shell.adopt(later.clone(), folder.clone(), window, cx);
            });
            made = Some(later);
        })
        .unwrap();
        made.unwrap()
    };
    cx.update(|cx| assert!(!later.read(cx).pane_open(), "a later session starts closed"));
    // A file an earlier build wrote, with the Settings sheet's size in it,
    // still loads; the key is dropped at the next write.
    let old = home.path().join("earlier.json");
    std::fs::write(&old, r#"{"pane_open":true,"settings_size":[1180.0,790.0]}"#).unwrap();
    assert!(WindowState::load(&old).pane_open);
}

/// A pane that was closed stays closed, on the tab it was left on; a kept
/// sidebar width out of 200 to 420 px comes back brought into it.
pub(crate) fn a_closed_pane_stays_closed(context: impl Fn() -> HeadlessAppContext) {
    let folder = super::sessions::folder("kept-state-closed");
    for (kept, drawn) in [(900., 420.), (120., 200.)] {
        let mut cx = context();
        let state = WindowState {
            pane_tab: Tab::Changes,
            sidebar_width: Some(kept),
            ..WindowState::default()
        };
        let (_, shell, session_view) = launch(&mut cx, None, state, &folder);
        cx.update(|cx| {
            let session_view = session_view.read(cx);
            assert!(!session_view.pane_open());
            assert_eq!(session_view.pane_tab(), Tab::Changes);
            let width = shell.read(cx).dock().width();
            assert!((width - drawn).abs() < 0.5, "{kept} comes back as {width}");
        });
    }
}

pub(crate) fn run(context: impl Fn() -> HeadlessAppContext) {
    what_was_left_comes_back(&context);
    a_closed_pane_stays_closed(&context);
}
