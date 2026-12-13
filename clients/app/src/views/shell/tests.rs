//! The window's tests: what a search opens at, and the pins of the window's
//! state. A pin opens a window of scripted sessions on gpui's test platform
//! ([`window_of`]), on Linux as on macOS, and reads state, never bounds: what
//! a frame lays out is the boards'.

mod lists;
mod pinned_for_6b;
mod redraw;
mod sessions;
mod sidebar;

use gpui::{TestAppContext, WindowHandle};
use gpui_kit::component::Root;

use agent::capabilities_core::SessionMeta;
use agent::model::Message;

use super::*;

#[test]
fn a_search_opens_at_the_first_turn_whose_words_or_answer_hold_it() {
    let messages = [
        Message::user("what does the bridge do?"),
        Message::assistant_text("It hands calls to the runtime."),
        Message::user("and the Events?"),
        Message::assistant_text("They come back over a channel."),
        Message::user("thanks"),
        Message::assistant_text("Anything else about the channel?"),
    ];
    assert_eq!(turn_holding(&messages, "bridge"), Some(0));
    assert_eq!(
        turn_holding(&messages, "EVENTS"),
        Some(1),
        "any case, in what you said"
    );
    assert_eq!(
        turn_holding(&messages, "channel"),
        Some(1),
        "the first of two"
    );
    assert_eq!(turn_holding(&messages, "nowhere"), None);
}

/// A `!cmd` saved into the first message is a step above it, a turn of
/// its own in the window; one saved into a later message is shown at the
/// end of the turn before. A hit in a run opens on the turn that shows
/// it, never on the message that carried it.
#[test]
fn a_run_saved_into_the_first_message_moves_the_turn_a_search_opens_on() {
    use agent::model::{Part, Role};

    let run = |command: &str, output: &str| {
        let run = agent::shell::Run {
            block: agent::shell::local_tool_block(
                agent::turn::LOCAL_RUN,
                serde_json::json!({ "value": command }),
                agent::turn::ToolStatus::Done,
                output,
                None,
            ),
            during_turn: false,
            printed: false,
        };
        Part::Text {
            content: run.for_model(1_000).into(),
        }
    };
    let said = |words: &str| Part::Text {
        content: words.into(),
    };
    let messages = [
        Message::new(
            Role::User,
            vec![said("what is here?"), run("echo needle", "needle")],
        ),
        Message::assistant_text("A project."),
        Message::new(
            Role::User,
            vec![said("and the bridge?"), run("ls bridge", "haystack.rs")],
        ),
        Message::assistant_text("It hands calls over."),
    ];
    assert_eq!(turn_holding(&messages, "here"), Some(1));
    assert_eq!(turn_holding(&messages, "bridge"), Some(1), "its run first");
    assert_eq!(turn_holding(&messages, "calls over"), Some(2));
    assert_eq!(turn_holding(&messages, "needle"), Some(0));
    assert_eq!(turn_holding(&messages, "haystack"), Some(1));
    assert_eq!(turn_holding(&messages, "shell command"), None);
}

/// The folders the workspaces of [`window_of`] are made in, in order.
const FOLDERS: [&str; 4] = ["alpha", "beta", "gamma", "delta"];

/// A window of scripted sessions: the shell, the sessions in the order they
/// were adopted, and each workspace's folder.
pub(super) struct Opened {
    pub(super) window: WindowHandle<Root>,
    pub(super) shell: Entity<Shell>,
    pub(super) sessions: Vec<Entity<Workspace>>,
    pub(super) folders: Vec<PathBuf>,
    /// Where the folders are; gone with the window.
    home: tempfile::TempDir,
}

/// Run the window until it is parked, with what the runtime sent it
/// delivered (`bridge::settle`).
pub(super) fn settle(cx: &TestAppContext) {
    crate::bridge::settle(|| cx.run_until_parked());
}

/// What a scripted session knows of its model.
pub(super) fn facts() -> crate::facts::Facts {
    let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
    crate::facts::Facts::new(agent::Config::default(), Some(model))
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
pub(super) fn window_of(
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
        capability_mcp::register(),
        Arc::clone(&saver),
        agent::StorageDirs::at(home),
        home,
    );
    Env {
        fleet,
        bridge: Bridge::new().unwrap(),
        memory: memory.handle(),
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
                let ws = cx.new(|cx| {
                    let mut ws = Workspace::new(None, None, facts(), folder.clone(), window, cx);
                    ws.hold_clock_still();
                    ws.set_sessions(Vec::new(), id.map(str::to_string));
                    ws
                });
                shell.adopt(ws.clone(), folder, window, cx);
                sessions.push(ws);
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
        self.sessions.iter().position(|ws| *ws == front)
    }

    /// Which of [`Self::sessions`] are open, in the window's order.
    pub(super) fn open(&self, cx: &mut TestAppContext) -> Vec<usize> {
        let open: Vec<Entity<Workspace>> = self.read(cx, |shell, _| {
            shell
                .sessions
                .open
                .iter()
                .map(|slot| slot.ws.clone())
                .collect()
        });
        open.iter()
            .filter_map(|ws| self.sessions.iter().position(|known| known == ws))
            .collect()
    }
}
