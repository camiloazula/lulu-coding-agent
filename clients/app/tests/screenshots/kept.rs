//! What the app keeps between launches (`app.md` §6, §7), through the state
//! file: the review pane's width, whether it was open and on which tab, and
//! the Settings window's size. A first launch leaves the state in a file of a
//! temporary home; a second app, a fresh context over the same file, comes up
//! as it was left.

#![allow(
    clippy::panic,
    reason = "a test that waited in vain says what it waited for"
)]

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::Root;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::bridge::Bridge;
use lulu_app::notify::Recorder;
use lulu_app::settings::Saver;
use lulu_app::views::settings::{self, Show};
use lulu_app::views::{Env, Shell, Tab, Workspace};
use lulu_app::window_state::{WindowState, FILE};

use super::sessions::session;

/// A window over a shell with one scripted session in `folder`, which has
/// been given what `state` says was kept. `env` is the shell's, if it is to
/// write.
fn launch(
    cx: &mut HeadlessAppContext,
    env: Option<Env>,
    state: WindowState,
    folder: &Path,
) -> (WindowHandle<Root>, Entity<Shell>, Entity<Workspace>) {
    let mut out = None;
    let handle = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let ws = session(window, cx, folder, None, None);
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(env, state, window, cx);
                shell.set_poster(Box::new(Recorder::default()));
                shell.adopt(ws.clone(), folder.to_path_buf(), window, cx);
                shell
            });
            out = Some((shell.clone(), ws));
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    let (shell, ws) = out.unwrap();
    (handle, shell, ws)
}

fn wait_until(cx: &mut HeadlessAppContext, what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "waited ten seconds for {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
        cx.run_until_parked();
    }
}

/// The Settings window of `cx`: the one window that is not `shell`'s.
fn settings_window(cx: &mut HeadlessAppContext, shell: WindowHandle<Root>) -> WindowHandle<Root> {
    cx.update(|cx| {
        cx.windows()
            .into_iter()
            .find(|window| *window != shell.into())
            .and_then(|window| window.downcast::<Root>())
    })
    .expect("the Settings window is open")
}

fn size_of(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) -> (f32, f32) {
    cx.update_window(handle.into(), |_, window, _| {
        let size = window.bounds().size;
        (f32::from(size.width), f32::from(size.height))
    })
    .unwrap()
}

/// The pane's width, whether it was open and on which tab, and the Settings
/// window's size are in the file after a launch, and come back in the next.
pub(crate) fn what_was_left_comes_back(context: impl Fn() -> HeadlessAppContext) {
    let home = tempfile::tempdir().unwrap();
    let state_path = home.path().join(FILE);
    let folder = super::sessions::folder("kept-state");

    // The first launch: nothing is kept yet. The pane is opened on Changes
    // and made wider, and Settings is dragged to a size of its own.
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
            capability_mcp::register(),
            capability_browser::register(),
            Arc::clone(&saver),
            agent::StorageDirs::at(home.path()),
            &folder,
        );
        let env = Env {
            fleet,
            bridge,
            memory: memory.handle(),
            saver,
            state_path: Some(state_path.clone()),
        };
        let first = WindowState::load(&state_path);
        assert_eq!(first, WindowState::default(), "nothing kept yet");
        let (handle, shell, ws) = launch(&mut cx, Some(env), first, &folder);
        cx.update(|cx| {
            assert!(!ws.read(cx).pane_open(), "the pane starts closed");
            assert_eq!(settings::kept_size(cx), None);
        });
        cx.update_window(handle.into(), |_, window, cx| {
            ws.update(cx, |ws, cx| {
                ws.set_pane_width(600., cx);
                ws.open_pane(Tab::Changes, window, cx);
            });
        })
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let (backend, _) = super::settings::backend(&agent::Config::default(), dir.path());
        cx.update(|cx| {
            settings::open_with(backend, Show::default(), cx).expect("Settings opens");
        });
        let window = settings_window(&mut cx, handle);
        cx.update_window(window.into(), |_, window, cx| {
            window.resize(size(px(1180.), px(790.)));
            // What the platform tells the window when the user drags its edge.
            window.bounds_changed(cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(size_of(&mut cx, window), (1180., 790.), "it was resized");
        // The shell keeps the state a moment after a change; the test asks for it
        // at once.
        cx.update(|cx| shell.update(cx, Shell::keep_now));
        wait_until(&mut cx, "the state to be written", || {
            let kept = WindowState::load(&state_path);
            kept.pane_open && kept.settings_size == Some((1180., 790.))
        });
        let kept = WindowState::load(&state_path);
        assert_eq!(kept.pane_width, Some(600.));
        assert_eq!(kept.pane_tab, Tab::Changes);
    }

    // The next launch reads the file: the pane comes back open on Changes at
    // its width, and Settings opens at the size it had.
    let mut cx = context();
    let kept = WindowState::load(&state_path);
    let (handle, shell, ws) = launch(&mut cx, None, kept, &folder);
    cx.update(|cx| {
        let ws = ws.read(cx);
        assert!(ws.pane_open(), "the pane was open");
        assert_eq!(ws.pane_tab(), Tab::Changes, "on the tab it was on");
        assert!((ws.pane_width() - 600.).abs() < 0.5, "at the width it had");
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
    // Settings, from the app's state, opens at the size it had.
    let dir = tempfile::tempdir().unwrap();
    let (backend, _) = super::settings::backend(&agent::Config::default(), dir.path());
    cx.update(|cx| {
        settings::open_with(backend, Show::default(), cx).expect("Settings opens");
    });
    let window = settings_window(&mut cx, handle);
    assert_eq!(
        size_of(&mut cx, window),
        (1180., 790.),
        "Settings opens at the size it had"
    );
}

/// A pane that was closed stays closed, on the tab it was left on.
pub(crate) fn a_closed_pane_stays_closed(context: impl Fn() -> HeadlessAppContext) {
    let folder = super::sessions::folder("kept-state-closed");
    let mut cx = context();
    let state = WindowState {
        pane_tab: Tab::Changes,
        ..WindowState::default()
    };
    let (_, _, ws) = launch(&mut cx, None, state, &folder);
    cx.update(|cx| {
        let ws = ws.read(cx);
        assert!(!ws.pane_open());
        assert_eq!(ws.pane_tab(), Tab::Changes);
    });
}

pub(crate) fn run(context: impl Fn() -> HeadlessAppContext) {
    what_was_left_comes_back(&context);
    a_closed_pane_stays_closed(&context);
}
