//! Closing a session or a workspace, and a workspace's own project config
//! (`app.md` §13), headless: the ask's board and the flows on scripted
//! sessions, then the same on real agents against a loopback fake model: one
//! closes mid-turn and asks first, the others go on, and a second workspace
//! runs on its own `.lulu/config.yaml` with the TUI's notices.

use crate::Settle as _;
use std::path::{Path, PathBuf};

use agent::commands::Builtin;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, HeadlessAppContext};
use lulu_app::keymap::{Act, Do};
use lulu_app::views::{SessionView, Shell};
use lulu_app::window_state::WindowState;

use super::boards::{capture, has};
use super::cards::{click, press, render};
use super::live::LiveWindow;
use super::sessions::{
    bridge_question, cx_ref, folder, handle_of, rig, say, session, wait_until, Rig,
};

/// A lulu workspace and a coco workspace, one session in each, the one at
/// `front` in front.
fn two_workspaces(cx: &mut HeadlessAppContext, front: usize, lulu: &Path, coco: &Path) -> Rig {
    rig(cx, 1440., front, true, None, |window, cx| {
        let here = session(window, cx, lulu, Some("s-run"), None);
        let there = session(window, cx, coco, Some("s-bridge"), None);
        vec![here, there]
    })
}

fn asked(cx: &mut HeadlessAppContext, rig: &Rig) -> Option<(String, String)> {
    cx.update(|cx| {
        rig.shell
            .read(cx)
            .closing()
            .asked()
            .map(|(title, body)| (title.to_string(), body.to_string()))
    })
}

fn open_count(cx: &mut HeadlessAppContext, rig: &Rig) -> usize {
    cx.update(|cx| rig.shell.read(cx).sessions().count())
}

/// The Close ask board (§9.11, §13): a turn running in the session in front
/// of two workspaces, `⌘W` pressed, and the card that asks before it stops.
pub(crate) fn ask_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let file = lulu.join(super::cards::SHELL_RS);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, super::boards::KEYS_BEFORE).unwrap();
    let rig = two_workspaces(&mut cx, 1, &lulu, &coco);
    rig.begin(&mut cx, 1, "refactor the bridge");
    rig.play(
        &mut cx,
        1,
        vec![super::boards::read("c1", super::cards::SHELL_RS)],
    );
    assert_eq!(
        asked(&mut cx, &rig),
        None,
        "nothing asks until a close does"
    );
    press(&mut cx, rig.handle, "cmd-w");
    assert_eq!(
        asked(&mut cx, &rig),
        Some((
            "Close “Refactor the bridge”?".to_string(),
            "A turn is running; closing stops it.".to_string()
        ))
    );
    for part in ["close-ask", "close-ask-yes", "close-ask-no"] {
        assert!(has(&mut cx, rig.handle, part), "{part} is drawn");
    }
    capture(
        &mut cx,
        rig.handle,
        out,
        &super::golden::named("app-close-ask", dark),
    );
}

/// A session closes from `⌘W` and its row; a turn running or a question
/// waiting asks first, `esc` and Keep open leave it, and the others go on.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn closing_a_session(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 1, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-run"), None),
            session(window, cx, &coco, Some("s-bridge"), None),
            session(window, cx, &coco, Some("s-3"), None),
        ]
    });
    rig.begin(&mut cx, 1, "refactor the bridge");
    rig.play(&mut cx, 1, vec![super::boards::text("Working.")]);
    // `⌘W` with the `@` picker open closes the picker, not the session.
    cx.update(|cx| {
        rig.sessions[1].update(cx, |ws, cx| {
            let entry = |path: &str| agent::file_picker::FileEntry {
                rel_path: path.to_string(),
                name: path.to_string(),
                is_dir: false,
                len: 0,
            };
            ws.set_file_index(vec![entry("tui.rs"), entry("typed.rs")], cx);
        });
    });
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.input("look at @tui", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(
        cx.update(|cx| rig.sessions[1].read(cx).files_open()),
        "the picker shows"
    );
    press(&mut cx, rig.handle, "cmd-w");
    assert!(
        !cx.update(|cx| rig.sessions[1].read(cx).files_open()),
        "⌘W closed it"
    );
    assert_eq!(asked(&mut cx, &rig), None, "and nothing else");
    assert_eq!(open_count(&mut cx, &rig), 3);
    cx.update_window(rig.handle.into(), |_, window, cx| {
        rig.sessions[1].update(cx, |ws, cx| ws.set_composer_text("", window, cx));
    })
    .unwrap();

    // A message queued behind the turn and a half-written one.
    cx.update(|cx| {
        rig.sessions[1].update(cx, |ws, cx| {
            ws.queue_message("then the shell card".into(), cx);
        });
    });
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.input("and also", cx);
    })
    .unwrap();

    // A running turn asks, and says what else goes. `esc` keeps it, as does
    // `⏎` (the composer's own key: it never closes) and the button.
    press(&mut cx, rig.handle, "cmd-w");
    let (title, body) = asked(&mut cx, &rig).expect("a running turn asks first");
    assert_eq!(title, "Close “Refactor the bridge”?");
    assert_eq!(
        body,
        "A turn is running; closing stops it. It also drops 1 queued message and the draft."
    );
    assert_eq!(open_count(&mut cx, &rig), 3, "nothing closed yet");
    press(&mut cx, rig.handle, "escape");
    assert_eq!(asked(&mut cx, &rig), None, "esc keeps it");
    assert_eq!(open_count(&mut cx, &rig), 3);
    press(&mut cx, rig.handle, "cmd-w");
    press(&mut cx, rig.handle, "enter");
    assert_eq!(asked(&mut cx, &rig), None, "⏎ keeps it");
    assert_eq!(open_count(&mut cx, &rig), 3);
    // The card is centred in the window on a scrim over all of it, the
    // sidebar too; a press on the scrim keeps, and what is under it is not
    // pressed.
    press(&mut cx, rig.handle, "cmd-w");
    cx.update_window(rig.handle.into(), |_, window, _| {
        let card = window.find("close-ask").bounds().center();
        let size = window.viewport_size();
        assert!(
            (card.x.as_f32() - size.width.as_f32() / 2.).abs() <= 1.,
            "centred across"
        );
        assert!(
            (card.y.as_f32() - size.height.as_f32() / 2.).abs() <= 1.,
            "centred down"
        );
        assert!(window.try_find("close-ask-scrim").is_some(), "on a scrim");
    })
    .unwrap();
    // The sidebar's toggle is under the scrim.
    click(&mut cx, rig.handle, "sidebar-toggle");
    assert_eq!(asked(&mut cx, &rig), None, "a press on the scrim keeps it");
    assert_eq!(open_count(&mut cx, &rig), 3);
    assert!(
        has(&mut cx, rig.handle, "sidebar"),
        "and the toggle under the scrim was not pressed"
    );
    // The workspace's key, with the session's ask up, asks about the
    // workspace instead.
    press(&mut cx, rig.handle, "cmd-w");
    press(&mut cx, rig.handle, "cmd-shift-w");
    let (title, body) = asked(&mut cx, &rig).expect("the workspace's own ask");
    assert_eq!(title, "Close coco-mcp-inspector?");
    assert_eq!(
        body,
        "2 sessions open in it (1 running); closing stops their turns. It also drops 1 queued \
         message and 1 draft."
    );
    click(&mut cx, rig.handle, "close-ask-no");
    assert_eq!(open_count(&mut cx, &rig), 3);
    press(&mut cx, rig.handle, "cmd-w");
    click(&mut cx, rig.handle, "close-ask-no");
    assert_eq!(asked(&mut cx, &rig), None, "Keep open keeps it");
    assert_eq!(open_count(&mut cx, &rig), 3);
    assert!(
        cx.update(|cx| rig.sessions[1].read(cx).conversation.running()),
        "the turn goes on"
    );

    // The key that asked, pressed again, closes; the neighbour in its
    // workspace comes to the front.
    press(&mut cx, rig.handle, "cmd-w");
    press(&mut cx, rig.handle, "cmd-w");
    assert_eq!(asked(&mut cx, &rig), None);
    assert_eq!(open_count(&mut cx, &rig), 2, "the session closed");
    cx.update(|cx| {
        let shell = rig.shell.read(cx);
        assert_eq!(
            shell.sessions().front().map(Entity::entity_id),
            Some(rig.sessions[2].entity_id()),
            "its workspace's other session is in front"
        );
        assert_eq!(
            shell.lists().groups().len(),
            2,
            "its workspace stays listed"
        );
    });

    // Nothing going on: closed at once, by its row, without being in front.
    cx.update_window(rig.handle.into(), |_, window, cx| {
        rig.shell
            .update(cx, |shell, cx| shell.switch_to(0, window, cx));
    })
    .unwrap();
    // Its row's menu, on a right click, offers Close above Delete…, and
    // Close on an idle session closes at once.
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.right_click(("session", 4_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    let words = cx.update(|cx| rig.shell.read(cx).menus().words());
    let close = words.iter().position(|word| *word == "Close");
    assert!(
        close.is_some() && words.last().map(String::as_str) == Some("Delete…"),
        "{words:?}"
    );
    click(&mut cx, rig.handle, ("menu-item", close.unwrap()));
    assert!(!cx.update(|cx| rig.shell.read(cx).menus().is_open()));
    assert_eq!(asked(&mut cx, &rig), None, "an idle session does not ask");
    assert_eq!(open_count(&mut cx, &rig), 1);
    cx.update(|cx| {
        let shell = rig.shell.read(cx);
        assert_eq!(
            shell.sessions().front().map(Entity::entity_id),
            Some(rig.sessions[0].entity_id()),
            "closing another row leaves the front where it was"
        );
    });

    // A question waiting asks too, and closing it takes the badge back.
    cx.update(|cx| {
        rig.sessions[0].update(cx, |ws, cx| {
            ws.begin_turn("make the shell card say skip", cx);
            ws.apply_events(bridge_question(7), cx);
        });
    });
    cx.settle();
    assert_eq!(rig.record.borrow().badge, 1, "it waits on you");
    press(&mut cx, rig.handle, "cmd-w");
    let (_, body) = asked(&mut cx, &rig).expect("a waiting question asks first");
    assert_eq!(
        body,
        "A question is waiting on you; closing stops the turn without answering it."
    );
    click(&mut cx, rig.handle, "close-ask-yes");
    assert_eq!(open_count(&mut cx, &rig), 0);
    assert_eq!(rig.record.borrow().badge, 0, "nothing waits any more");
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).lists().groups().len()),
        2,
        "the workspaces stay"
    );
}

/// A workspace closes with its sessions, asking when any is busy, and leaves
/// the sidebar; with none left the window says so.
pub(crate) fn closing_a_workspace(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (super::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 1, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, Some("s-run"), None),
            session(window, cx, &coco, Some("s-bridge"), None),
            session(window, cx, &coco, Some("s-3"), None),
        ]
    });
    rig.begin(&mut cx, 1, "refactor the bridge");
    rig.play(&mut cx, 1, bridge_question(3));
    press(&mut cx, rig.handle, "cmd-shift-w");
    let (title, body) = asked(&mut cx, &rig).expect("a waiting question asks first");
    assert_eq!(title, "Close coco-mcp-inspector?");
    assert_eq!(
        body,
        "2 sessions open in it (1 waiting on you); closing stops their turns."
    );
    click(&mut cx, rig.handle, "close-ask-no");
    assert_eq!(open_count(&mut cx, &rig), 3, "kept");
    press(&mut cx, rig.handle, "cmd-shift-w");
    press(&mut cx, rig.handle, "enter");
    assert_eq!(open_count(&mut cx, &rig), 3, "⏎ keeps it");
    press(&mut cx, rig.handle, "cmd-shift-w");
    press(&mut cx, rig.handle, "cmd-shift-w");
    assert_eq!(open_count(&mut cx, &rig), 1, "both sessions closed with it");
    cx.update(|cx| {
        let shell = rig.shell.read(cx);
        assert_eq!(shell.lists().groups().len(), 1, "it left the sidebar");
        assert_eq!(shell.lists().groups()[0].path, lulu);
        assert_eq!(shell.sessions().front_index(), 0);
    });
    assert_eq!(rig.record.borrow().badge, 0);
    assert!(!has(&mut cx, rig.handle, ("group", 1_usize)));

    // Idle: no ask. The last workspace takes the window's sessions with it,
    // and the window says there is nothing open.
    // Its header's menu closes it: Close workspace after New session and
    // Reveal folder.
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.right_click(("group", 0_usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(
        cx.update(|cx| rig.shell.read(cx).menus().words()),
        [
            "New session",
            "New session in a worktree",
            "Reveal folder",
            "Edit project…",
            "Archive all done",
            "Close project"
        ]
    );
    click(&mut cx, rig.handle, ("menu-item", 5_usize));
    render(&mut cx, rig.handle);
    assert_eq!(asked(&mut cx, &rig), None);
    cx.update(|cx| {
        let shell = rig.shell.read(cx);
        assert_eq!(shell.sessions().count(), 0);
        assert!(shell.lists().groups().is_empty());
    });
    assert!(has(&mut cx, rig.handle, "no-workspace"));
    assert!(!has(&mut cx, rig.handle, "composer"));

    // With nothing open the app's own acts are still heard, the way the menu
    // bar asks for them: Help and About open the sheet over the empty window
    // (`⌘,` and `⌘Q` take the same road), and `esc` closes it.
    cx.update(lulu_app::views::on_app_action);
    for act in [Act::Command(Builtin::Keys), Act::About] {
        assert!(!cx.update(|cx| rig.shell.read(cx).sheet_open()));
        cx.update_window(rig.handle.into(), |_, window, cx| {
            window.dispatch_action(Box::new(Do(act)), cx);
        })
        .unwrap();
        render(&mut cx, rig.handle);
        assert!(
            cx.update(|cx| rig.shell.read(cx).sheet_open()),
            "{act:?} with no workspace open opens the sheet"
        );
        press(&mut cx, rig.handle, "escape");
        assert!(
            !cx.update(|cx| rig.shell.read(cx).sheet_open()),
            "esc closed it"
        );
    }

    // And the window still hears its keys: `⌘O` opens Open project.
    assert!(!cx.update(|cx| rig.shell.read(cx).project_dialog().opening()));
    press(&mut cx, rig.handle, "cmd-o");
    assert!(
        cx.update(|cx| rig.shell.read(cx).project_dialog().opening()),
        "⌘O with no project open opens Open project"
    );
}

/// The first step of [`then_close_and_own_config`]: the second workspace
/// closes. It gives the first session, which the steps after it read.
fn the_second_workspace_closes(live: &mut LiveWindow<'_>) -> Entity<SessionView> {
    let (cx, handle, shell) = (&mut *live.cx, live.handle, &live.shell);
    let fleet = &live.fleet;
    let state_path = live.state_path.as_path();
    let ws_at = |cx: &mut HeadlessAppContext, at: usize| -> Entity<SessionView> {
        cx.update(|cx| shell.read(cx).sessions().session(at).cloned().unwrap())
    };
    let first = ws_at(cx, 0);
    let first_folder = cx.update(|cx| first.read(cx).folder().to_path_buf());

    // The second workspace closes with every session open in it, none of
    // them busy, so nothing asks; its agents stop and the app forgets it.
    let there = cx.update(|cx| {
        let shell = shell.read(cx);
        (0..shell.sessions().count())
            .filter(|at| {
                shell
                    .sessions()
                    .session(*at)
                    .is_some_and(|ws| ws.read(cx).folder() != first_folder.as_path())
            })
            .count()
    });
    assert!(there >= 2, "several sessions open in the second workspace");
    let (before_open, before_running) = (
        cx.update(|cx| shell.read(cx).sessions().count()),
        fleet.running(),
    );
    assert_eq!(before_open, before_running, "one agent for each session");
    let second = cx.update(|cx| shell.read(cx).lists().groups()[1].path.clone());
    cx.update_window(handle, |_, window, cx| {
        shell.update(cx, |shell, cx| shell.close_workspace(1, window, cx));
    })
    .unwrap();
    cx.update(|cx| {
        let shell = shell.read(cx);
        assert_eq!(shell.closing().asked(), None, "nothing is running in it");
        assert_eq!(shell.sessions().count(), before_open - there);
        assert_eq!(shell.lists().groups().len(), 1, "it left the sidebar");
        assert_eq!(
            shell
                .sessions()
                .front()
                .map(|ws| ws.read(cx).folder().to_path_buf()),
            Some(first_folder.clone()),
            "the first workspace is in front"
        );
    });
    wait_until(cx, handle, "the closed agents to stop", |_| {
        fleet.running() == before_running - there
    });
    cx.update(|cx| shell.update(cx, Shell::keep_now));
    wait_until(cx, handle, "the app to forget the workspace", |_| {
        !WindowState::load(state_path).workspaces.contains(&second)
    });
    assert!(
        WindowState::load(state_path)
            .workspaces
            .contains(&first_folder),
        "and keep the other"
    );
    first
}

/// The request's model.
fn model_of(body: &str) -> String {
    let request: serde_json::Value = serde_json::from_str(body).unwrap();
    request["model"].as_str().unwrap_or_default().to_string()
}

/// Where the project's workspace is in the sidebar.
fn group_of(cx: &mut HeadlessAppContext, shell: &Entity<Shell>, project_key: &Path) -> usize {
    cx.update(|cx| {
        shell
            .read(cx)
            .lists()
            .groups()
            .iter()
            .position(|group| group.key == project_key)
            .expect("the project's workspace is listed")
    })
}

/// A third workspace with a project config of its own, beside the first
/// session: what the steps of [`then_close_and_own_config`] after the
/// second workspace's close share.
pub(crate) struct ProjectWorkspace<'w, 'a> {
    live: &'w mut LiveWindow<'a>,
    first: Entity<SessionView>,
    /// The folder the project is made in, kept for the steps.
    _parent: tempfile::TempDir,
    project: PathBuf,
    bravo: Entity<SessionView>,
    /// The project's folder as the sidebar keys it.
    project_key: PathBuf,
}

impl<'w, 'a> ProjectWorkspace<'w, 'a> {
    /// A third workspace with a project config of its own.
    fn open(live: &'w mut LiveWindow<'a>, first: Entity<SessionView>) -> Self {
        let cx = &mut *live.cx;
        let handle = live.handle;
        let shell = &live.shell;
        let parent = tempfile::tempdir().unwrap();
        let project = parent.path().join("bravo-project");
        std::fs::create_dir_all(project.join(".lulu")).unwrap();
        std::fs::write(
            project.join(".lulu/config.yaml"),
            "model: {provider: openai, id: project-model}\n\
             telemetry: {endpoint: 'http://example.test/spans'}\n\
             capabilities: {io-local: {configurations: {sandbox: false}}}\n",
        )
        .unwrap();
        let open_before = cx.update(|cx| shell.read(cx).sessions().count());
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.open_workspace(project.clone(), window, cx);
            });
        })
        .unwrap();
        wait_until(cx, handle, "the project's agent", |cx| {
            cx.update(|cx| shell.read(cx).sessions().count() == open_before + 1)
        });
        let bravo = cx.update(|cx| shell.read(cx).sessions().front().cloned().unwrap());
        cx.update(|cx| {
            let ws = bravo.read(cx);
            assert_eq!(ws.folder(), project.as_path());
            assert_eq!(
                ws.facts.config().model.as_ref().map(ToString::to_string).as_deref(),
                Some("openai:project-model"),
                "the project's model, not the user's"
            );
            let file = agent::text::path_text(&project.join(".lulu/config.yaml"));
            assert!(
                ws.notices.iter().any(|notice| notice.ends_with(
                    "sets telemetry.endpoint, which lulu ignores: telemetry is configured in your \
                     own config file only (/telemetry)."
                ) && notice.contains("bravo-project/.lulu/config.yaml")),
                "{file}: {:?}",
                ws.notices
            );
            assert!(
                ws.notices.iter().any(|notice| notice
                    .contains("sets capabilities.io-local.sandbox, which lulu ignores: a project may set only harmless settings")),
                "{:?}",
                ws.notices
            );
            assert!(
                first.read(cx).facts.config().model.as_ref().map(ToString::to_string).as_deref()
                    != Some("openai:project-model"),
                "the first workspace is not the project's"
            );
        });
        Self {
            live,
            first,
            _parent: parent,
            project,
            bravo,
            project_key: PathBuf::new(),
        }
    }

    /// The project's turn runs on the project's model; the first workspace's on the user's.
    fn its_turn_runs_on_its_model(&mut self) {
        let (cx, handle, shell) = (&mut *self.live.cx, self.live.handle, &self.live.shell);
        let requests = &self.live.requests;
        // The turn runs on the project's model; the first workspace's on the user's.
        let seen = requests.lock().unwrap().len();
        say(cx, handle, "say hello from the project");
        wait_until(cx, handle, "the project's turn", |cx| {
            cx.update(|cx| {
                let ws = self.bravo.read(cx);
                !ws.conversation.running() && ws.conversation.turns().iter().any(|turn| turn.done)
            })
        });
        {
            let log = requests.lock().unwrap();
            let chat = log[seen..]
                .iter()
                .find(|body| body.contains("say hello from the project"))
                .expect("the project's request");
            assert_eq!(
                model_of(chat),
                "project-model",
                "the request names the project's model"
            );
        }
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(0, window, cx));
        })
        .unwrap();
        say(cx, handle, "say hello from the first workspace");
        wait_until(cx, handle, "the first workspace's turn", |cx| {
            cx.update(|cx| {
                let turns = self.first.read(cx).conversation.turns().len();
                let ws = self.first.read(cx);
                !ws.conversation.running()
                    && ws.conversation.turns().last().is_some_and(|turn| {
                        turn.message == Some("say hello from the first workspace") && turn.done
                    })
                    && turns > 0
            })
        });
        {
            let log = requests.lock().unwrap();
            let chat = log
                .iter()
                .rev()
                .find(|body| body.contains("say hello from the first workspace"))
                .expect("the first workspace's request");
            assert_ne!(model_of(chat), "project-model", "not the project's model");
        }
    }

    /// A running turn asks before it closes, stops, and is saved and opens again.
    fn a_running_turn_asks_then_stops_and_is_kept(&mut self) {
        let (cx, handle, shell) = (&mut *self.live.cx, self.live.handle, &self.live.shell);
        let fleet = &self.live.fleet;
        let requests = &self.live.requests;
        // A turn that is running in a session's first turn when it closes: the
        // ask, then the stop.
        let open_before = cx.update(|cx| shell.read(cx).sessions().count());
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.new_session(self.project.clone(), window, cx);
            });
        })
        .unwrap();
        wait_until(cx, handle, "a new session in the project", |cx| {
            cx.update(|cx| shell.read(cx).sessions().count() == open_before + 1)
        });
        let stuck = cx.update(|cx| shell.read(cx).sessions().front().cloned().unwrap());
        say(cx, handle, "stuck answer");
        wait_until(cx, handle, "the turn to be running", |cx| {
            cx.update(|cx| stuck.read(cx).conversation.running())
        });
        // The model has been asked: the turn is past what a cancel could miss.
        wait_until(cx, handle, "the model to be asked", |_| {
            requests
                .lock()
                .unwrap()
                .iter()
                .any(|body| body.contains("stuck answer"))
        });
        let (open_now, running_now) = (
            cx.update(|cx| shell.read(cx).sessions().count()),
            fleet.running(),
        );
        press(cx_ref(cx), handle_of(handle), "cmd-w");
        cx.update(|cx| {
            let shell = shell.read(cx);
            let (title, body) = shell.closing().asked().expect("a running turn asks first");
            assert_eq!(title, "Close “stuck answer”?");
            assert_eq!(body, "A turn is running; closing stops it.");
            assert_eq!(shell.sessions().count(), open_now, "still open");
        });
        assert_eq!(fleet.running(), running_now, "its agent runs on");
        // `⏎` is the composer's: it keeps, and never sends or closes.
        press(cx_ref(cx), handle_of(handle), "enter");
        assert!(cx.update(|cx| shell.read(cx).closing().asked().is_none()));
        assert!(
            cx.update(|cx| stuck.read(cx).conversation.running()),
            "kept"
        );
        press(cx_ref(cx), handle_of(handle), "cmd-w");
        press(cx_ref(cx), handle_of(handle), "escape");
        assert!(cx.update(|cx| shell.read(cx).closing().asked().is_none()));
        press(cx_ref(cx), handle_of(handle), "cmd-w");
        click(cx_ref(cx), handle_of(handle), "close-ask-yes");
        cx.update(|cx| assert_eq!(shell.read(cx).sessions().count(), open_now - 1));
        wait_until(cx, handle, "its agent to stop", |_| {
            fleet.running() == running_now - 1
        });
        // The cancelled turn was saved while the agent stopped, and the sidebar
        // lists it once it has: the session stays, and opens again.
        self.project_key = self.project.canonicalize().unwrap();

        wait_until(cx, handle, "the closed session to be listed", |cx| {
            let group = group_of(cx, shell, &self.project_key);
            cx.update(|cx| {
                shell.read(cx).lists().groups()[group]
                    .saved
                    .iter()
                    .any(|row| row.title == "stuck answer")
            })
        });
        let group = group_of(cx, shell, &self.project_key);
        let id = cx.update(|cx| {
            shell.read(cx).lists().groups()[group]
                .saved
                .iter()
                .find(|row| row.title == "stuck answer")
                .map(|row| row.id.clone())
                .unwrap()
        });
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.open_session(&id, None, window, cx));
        })
        .unwrap();
        wait_until(cx, handle, "the closed session to open again", |cx| {
            cx.update(|cx| {
                shell.read(cx).sessions().count() == open_now
                    && shell.read(cx).sessions().front().is_some_and(|ws| {
                        ws.read(cx)
                            .conversation
                            .turns()
                            .first()
                            .and_then(|turn| turn.message)
                            == Some("stuck answer")
                    })
            })
        });
    }

    /// The others are unharmed: the first session answers again.
    fn the_others_are_unharmed(&mut self) {
        let (cx, handle, shell) = (&mut *self.live.cx, self.live.handle, &self.live.shell);
        // The others are unharmed: the first session answers again.
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(0, window, cx));
        })
        .unwrap();
        cx.update(|cx| {
            assert_eq!(
                shell.read(cx).sessions().front().map(Entity::entity_id),
                Some(self.first.entity_id()),
                "the first workspace's session is in front"
            );
        });
        say(cx, handle, "still here");
        wait_until(cx, handle, "the first session to answer again", |cx| {
            cx.update(|cx| {
                let ws = self.first.read(cx);
                !ws.conversation.running()
                    && ws
                        .conversation
                        .turns()
                        .last()
                        .is_some_and(|turn| turn.message == Some("still here") && turn.done)
            })
        });
    }

    /// The project's workspace closes with a session on its way into it, and is forgotten.
    fn it_closes_and_is_forgotten(&mut self) {
        let (cx, handle, shell) = (&mut *self.live.cx, self.live.handle, &self.live.shell);
        let fleet = &self.live.fleet;
        let saver = &self.live.saver;
        let state_path = self.live.state_path.as_path();
        // The project's workspace closes while a session is on its way into it:
        // that agent does not bring the workspace back, and nothing it used is
        // forgotten under it; the app forgets the workspace and its config.
        let running_with = fleet.running();
        let group = group_of(cx, shell, &self.project_key);
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.new_session(self.project.clone(), window, cx);
                shell.close_workspace(group, window, cx);
            });
        })
        .unwrap();
        cx.update(|cx| assert_eq!(shell.read(cx).lists().groups().len(), 1));
        let settled = std::time::Instant::now();
        while settled.elapsed() < std::time::Duration::from_secs(3) {
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.settle();
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
        }
        cx.update(|cx| {
            assert_eq!(
                shell.read(cx).lists().groups().len(),
                1,
                "a start that was on its way did not bring the workspace back"
            );
        });
        wait_until(cx, handle, "every agent of the workspace to stop", |_| {
            fleet.running() == running_with - 2
        });
        cx.update(|cx| shell.update(cx, Shell::keep_now));
        wait_until(cx, handle, "the app to forget the project", |_| {
            !WindowState::load(state_path)
                .workspaces
                .contains(&self.project)
        });
        // Forgotten: the folder runs on the user's own config again, whose model
        // is the last one chosen (a choice is saved as the default), never the
        // project's.
        wait_until(cx, handle, "its config to be forgotten", |_| {
            let model = saver.config_in(&self.project_key).model;
            model.is_some()
                && model == saver.global().model
                && model.as_ref().map(ToString::to_string).as_deref()
                    != Some("openai:project-model")
        });
    }
}

/// The live part, after the sessions test: closing the second workspace with
/// its sessions, a third workspace with a `.lulu/config.yaml` of its own that
/// chooses the model and sets what a project may not, a turn that closes
/// mid-turn and asks, and the first session still answering.
pub(crate) fn then_close_and_own_config(live: &mut LiveWindow<'_>) {
    let first = the_second_workspace_closes(live);
    let mut project = ProjectWorkspace::open(live, first);
    project.its_turn_runs_on_its_model();
    project.a_running_turn_asks_then_stops_and_is_kept();
    project.the_others_are_unharmed();
    project.it_closes_and_is_forgotten();
}
