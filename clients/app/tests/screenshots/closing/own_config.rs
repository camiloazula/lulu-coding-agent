//! The live part, after the sessions test: the second workspace closes, and
//! a third runs on a `.lulu/config.yaml` of its own.

use super::*;

/// The first step of [`then_close_and_own_config`]: the second workspace
/// closes. It gives the first session, which the steps after it read.
fn the_second_workspace_closes(live: &mut LiveWindow<'_>) -> Entity<SessionView> {
    let (cx, handle, shell) = (&mut *live.cx, live.handle, &live.shell);
    let fleet = &live.fleet;
    let state_path = live.state_path.as_path();
    let session_view_at = |cx: &mut HeadlessAppContext, at: usize| -> Entity<SessionView> {
        cx.update(|cx| shell.read(cx).sessions().session(at).cloned().unwrap())
    };
    let first = session_view_at(cx, 0);
    let first_folder = cx.update(|cx| first.read(cx).folder().to_path_buf());

    // The second workspace closes with every session open in it, none of
    // them busy, so nothing asks; its agents stop and the app forgets it.
    let there = cx.update(|cx| {
        let shell = shell.read(cx);
        (0..shell.sessions().count())
            .filter(|at| {
                shell.sessions().session(*at).is_some_and(|session_view| {
                    session_view.read(cx).folder() != first_folder.as_path()
                })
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
                .map(|session_view| session_view.read(cx).folder().to_path_buf()),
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
            let session_view = bravo.read(cx);
            assert_eq!(session_view.folder(), project.as_path());
            assert_eq!(
                session_view.facts.config().model.as_ref().map(ToString::to_string).as_deref(),
                Some("openai:project-model"),
                "the project's model, not the user's"
            );
            let file = agent::text::path_text(&project.join(".lulu/config.yaml"));
            assert!(
                session_view.notices.iter().any(|notice| notice.ends_with(
                    "sets telemetry.endpoint, which lulu ignores: telemetry is configured in your \
                     own config file only (/telemetry)."
                ) && notice.contains("bravo-project/.lulu/config.yaml")),
                "{file}: {:?}",
                session_view.notices
            );
            assert!(
                session_view.notices.iter().any(|notice| notice
                    .contains("sets capabilities.io-local.sandbox, which lulu ignores: a project may set only harmless settings")),
                "{:?}",
                session_view.notices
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
                let session_view = self.bravo.read(cx);
                !session_view.conversation.running()
                    && session_view
                        .conversation
                        .turns()
                        .iter()
                        .any(|turn| turn.done)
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
                let session_view = self.first.read(cx);
                !session_view.conversation.running()
                    && session_view
                        .conversation
                        .turns()
                        .last()
                        .is_some_and(|turn| {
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
        self.project_key = dunce::canonicalize(&self.project).unwrap();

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
                    && shell
                        .read(cx)
                        .sessions()
                        .front()
                        .is_some_and(|session_view| {
                            session_view
                                .read(cx)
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
                let session_view = self.first.read(cx);
                !session_view.conversation.running()
                    && session_view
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
