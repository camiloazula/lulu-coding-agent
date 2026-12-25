//! The window's tests: the pins of the window's state. A pin opens a window
//! of scripted sessions on gpui's test platform ([`window_of`]), on Linux as
//! on macOS, and reads state: what a frame lays out is the boards', and
//! `keyboard` reads bounds only to aim its press.

mod archive;
mod keyboard;
mod lists;
mod redraw;
mod row_flows;
mod row_keys;
mod row_menus;
mod sessions;
mod sidebar;

use std::time::Duration;

use gpui::{TestAppContext, WindowHandle};
use gpui_kit::component::Root;

use agent::capabilities_core::SessionMeta;

use super::*;
use crate::theme;
use crate::views::test_support::{facts, scratch_lulu_home, settle};

/// The folders the workspaces of [`window_of`] are made in, in order.
const FOLDERS: [&str; 4] = ["alpha", "beta", "gamma", "delta"];

/// A window of scripted sessions: the shell, the sessions in the order they
/// were adopted, and each workspace's folder.
pub(in crate::views) struct Opened {
    pub(in crate::views) window: WindowHandle<Root>,
    pub(in crate::views) shell: Entity<Shell>,
    pub(in crate::views) sessions: Vec<Entity<SessionView>>,
    pub(super) folders: Vec<PathBuf>,
    /// Where the folders are; gone with the window.
    home: tempfile::TempDir,
}

/// Saved sessions, `(id, title)`, newest first, a minute apart, read as the
/// sidebar reads the memory capability's list.
pub(super) fn saved(rows: &[(&str, &str)]) -> Vec<SessionRow> {
    let now = Clock::Still.now_utc();
    let mut when = now;
    let metas = rows
        .iter()
        .map(|(id, title)| {
            when -= chrono::Duration::minutes(1);
            SessionMeta {
                id: (*id).to_string(),
                timestamp: when.to_rfc3339(),
                model: String::new(),
                cwd: String::new(),
                turns: 1,
                title: Some((*title).to_string()),
                archived: false,
                pinned: None,
            }
        })
        .collect();
    crate::sessions::rows(metas, now, crate::clock::Zone::Utc)
}

/// A window with no agents over the workspaces `groups`, each with its saved
/// sessions (see [`saved`]), in folders named [`FOLDERS`], and the sessions
/// `open` adopted one after the other, each `(workspace, saved id)`: the last
/// is in front. The clocks are held.
pub(in crate::views) fn window_of(
    cx: &mut TestAppContext,
    groups: &[&[(&str, &str)]],
    open: &[(usize, Option<&str>)],
) -> Opened {
    window_with(cx, tempfile::tempdir().unwrap(), None, groups, open)
}

/// The agents' world of a window whose state is kept at `home`'s
/// [`crate::window_state::FILE`] and whose sessions are in `home`'s
/// `sessions`: what reads the lists, searches and keeps the window. It starts
/// no agent unless asked.
pub(super) fn env_in(home: &Path) -> Env {
    let memory = Arc::new(capability_memory::MemoryCapability::with_file_backend(
        home.join("sessions"),
    ));
    let saver = Arc::new(Saver::new(
        agent::Config::default(),
        agent::Config::default(),
        agent::config_writer::ConfigWriter::new(home.join("config.yaml")),
    ));
    let fleet = Fleet::new(
        Arc::clone(&memory),
        capability_mcp::McpCapability::shared(),
        Arc::clone(&saver),
        agent::StorageDirs::at(home),
        home,
    );
    Env {
        fleet,
        bridge: Bridge::new().unwrap(),
        memory: memory.session_memory(),
        saver,
        state_path: Some(home.join(crate::window_state::FILE)),
    }
}

/// [`window_of`], its workspaces' folders in `home`, on `env`.
pub(super) fn window_with(
    cx: &mut TestAppContext,
    home: tempfile::TempDir,
    env: Option<Env>,
    groups: &[&[(&str, &str)]],
    open: &[(usize, Option<&str>)],
) -> Opened {
    scratch_lulu_home();
    let folders: Vec<PathBuf> = FOLDERS[..groups.len()]
        .iter()
        .map(|name| {
            let folder = home.path().join(name);
            std::fs::create_dir_all(&folder).unwrap();
            folder
        })
        .collect();
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::install(cx);
    });
    let mut sessions = Vec::new();
    let mut made = None;
    // Under the root the app opens its window with, as the app's shell is.
    let window = cx.add_window(|window, cx| {
        let shell = cx.new(|cx| {
            let mut shell = Shell::new(env, WindowState::default(), window, cx);
            shell.hold_clock_still();
            for (folder, rows) in folders.iter().zip(groups) {
                shell.set_saved(folder, saved(rows), None);
            }
            for (at, id) in open {
                let folder = folders[*at].clone();
                let session_view = cx.new(|cx| {
                    let mut session_view =
                        SessionView::new(None, None, facts(), folder.clone(), window, cx);
                    session_view.hold_clock_still();
                    session_view.set_sessions(Vec::new(), id.map(str::to_string));
                    session_view
                });
                shell.adopt(session_view.clone(), folder, window, cx);
                sessions.push(session_view);
            }
            shell
        });
        made = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    settle(cx);
    Opened {
        window,
        shell: made.unwrap(),
        sessions,
        folders,
        home,
    }
}

impl Opened {
    /// The folder the window's workspaces and its agents' world are in.
    pub(super) fn home(&self) -> &Path {
        self.home.path()
    }

    /// Act on the shell, and let the window settle.
    pub(super) fn update<R>(
        &self,
        cx: &mut TestAppContext,
        act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> R,
    ) -> R {
        let result = cx
            .update_window(self.window.into(), |_, window, cx| {
                self.shell.update(cx, |shell, cx| act(shell, window, cx))
            })
            .unwrap();
        settle(cx);
        result
    }

    /// Read the shell.
    pub(super) fn read<R>(
        &self,
        cx: &mut TestAppContext,
        look: impl FnOnce(&Shell, &App) -> R,
    ) -> R {
        cx.update(|cx| look(self.shell.read(cx), cx))
    }

    /// Wait for `done` while the runtime works, settling the window: what
    /// crosses from the agents' runtime lands when it is done.
    pub(super) fn wait(
        &self,
        cx: &mut TestAppContext,
        what: &str,
        mut done: impl FnMut(&Shell, &App) -> bool,
    ) {
        let start = std::time::Instant::now();
        while !self.read(cx, &mut done) {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "waited for {what}"
            );
            std::thread::sleep(Duration::from_millis(10));
            settle(cx);
        }
    }

    /// Which of [`Self::sessions`] is in front.
    pub(super) fn front(&self, cx: &mut TestAppContext) -> Option<usize> {
        let front = self.read(cx, |shell, _| shell.sessions.front().cloned())?;
        self.sessions
            .iter()
            .position(|session_view| *session_view == front)
    }

    /// Which of [`Self::sessions`] are open, in the window's order.
    pub(super) fn open(&self, cx: &mut TestAppContext) -> Vec<usize> {
        let open: Vec<Entity<SessionView>> = self.read(cx, |shell, _| {
            shell
                .sessions
                .open
                .iter()
                .map(|slot| slot.session_view.clone())
                .collect()
        });
        open.iter()
            .filter_map(|session_view| self.sessions.iter().position(|known| known == session_view))
            .collect()
    }
}
