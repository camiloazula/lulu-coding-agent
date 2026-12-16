//! The live turn's chapter of two workspaces, each running a turn at once on a real agent.

use super::*;

pub(crate) fn wait_until(
    cx: &mut HeadlessAppContext,
    handle: gpui_kit::AnyWindowHandle,
    what: &str,
    mut ready: impl FnMut(&mut HeadlessAppContext) -> bool,
) {
    let started = Instant::now();
    while !ready(cx) {
        std::thread::sleep(Duration::from_millis(20));
        cx.settle();
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
        assert!(
            started.elapsed() < crate::live::DEADLINE,
            "timed out waiting for {what}"
        );
    }
}

/// The second workspace of the live part, beside the first, and what records
/// what the window posts: what the steps of [`then_two_workspaces`] share.
pub(crate) struct TwoWorkspaces<'w, 'a> {
    live: &'w mut LiveWindow<'a>,
    record: Rc<RefCell<Record>>,
    first: Entity<SessionView>,
    first_folder: PathBuf,
    second: Entity<SessionView>,
    second_folder: PathBuf,
    /// The folder the second workspace is made in, kept for the steps.
    _parent: tempfile::TempDir,
    /// The two sessions saved for the search to find.
    ids: Vec<String>,
    cwd: String,
}

impl<'w, 'a> TwoWorkspaces<'w, 'a> {
    /// The window posts to a recorder, and `⌘O` opens another folder: an
    /// agent of its own starts in it.
    fn open(live: &'w mut LiveWindow<'a>) -> Self {
        let cx = &mut *live.cx;
        let handle = live.handle;
        let shell = &live.shell;
        let recorder = Recorder::default();
        let record = Rc::clone(&recorder.0);
        cx.update(|cx| {
            lulu_app::keymap::bind(cx);
            shell.update(cx, |shell, cx| {
                shell.set_poster(Box::new(recorder));
                shell.set_active(true, cx);
            });
        });
        let first = cx.update(|cx| shell.read(cx).sessions().session(0).cloned().unwrap());
        let first_folder = cx.update(|cx| first.read(cx).folder().to_path_buf());

        // ⌘O opens another folder: an agent of its own starts in it.
        let parent = tempfile::tempdir().unwrap();
        let second_folder = parent.path().join("coco-mcp-inspector");
        std::fs::create_dir(&second_folder).unwrap();
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.open_workspace(second_folder.clone(), window, cx);
            });
        })
        .unwrap();
        wait_until(cx, handle, "the second agent", |cx| {
            cx.update(|cx| shell.read(cx).sessions().count() == 2)
        });
        let second = cx.update(|cx| shell.read(cx).sessions().session(1).cloned().unwrap());
        cx.update(|cx| {
            assert_eq!(
                shell.read(cx).sessions().front_index(),
                1,
                "the new workspace is in front"
            );
            assert_eq!(
                shell.read(cx).lists().groups().len(),
                2,
                "two workspaces in the sidebar"
            );
            assert!(second.read(cx).is_empty(), "an empty session");
        });
        Self {
            live,
            record,
            first,
            first_folder,
            second,
            second_folder,
            _parent: parent,
            ids: Vec::new(),
            cwd: String::new(),
        }
    }

    /// A turn in each workspace at once, and the second's session saved under its folder.
    fn a_turn_in_each_at_once(&mut self) {
        let (cx, handle, shell) = (&mut *self.live.cx, self.live.handle, &self.live.shell);
        // A turn in each workspace at once: the second is sent, the first brought
        // forward and sent while the second still runs.
        say(cx, handle, "slow answer two");
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(0, window, cx));
        })
        .unwrap();
        say(cx, handle, "slow answer one");
        wait_until(cx, handle, "both turns running at once", |cx| {
            cx.update(|cx| {
                self.first.read(cx).conversation.running()
                    && self.second.read(cx).conversation.running()
            })
        });
        wait_until(cx, handle, "both turns to end", |cx| {
            cx.update(|cx| {
                !self.first.read(cx).conversation.running()
                    && !self.second.read(cx).conversation.running()
            })
        });
        cx.update(|cx| {
            let turn = |session_view: &Entity<SessionView>| {
                session_view
                    .read(cx)
                    .conversation
                    .turns()
                    .last()
                    .and_then(|turn| turn.message.map(str::to_string))
            };
            assert_eq!(turn(&self.first).as_deref(), Some("slow answer one"));
            assert_eq!(turn(&self.second).as_deref(), Some("slow answer two"));
            assert_eq!(
                self.second.read(cx).state(),
                lulu_app::directory::SessionActivity::Done,
                "ended while the other was in front"
            );
        });
        let cards: Vec<_> = cx.update(|cx| {
            shell
                .read(cx)
                .announcements()
                .announced()
                .into_iter()
                .cloned()
                .collect()
        });
        assert!(
            cards
                .iter()
                .any(|notice| notice.kind == NoticeReason::Finished && notice.session == 2),
            "the finished turn is announced: {cards:?}"
        );

        // The second workspace's session is saved under its folder.
        wait_until(cx, handle, "the second session to be listed", |cx| {
            cx.update(|cx| {
                shell.read(cx).lists().groups().get(1).is_some_and(|group| {
                    group.saved.iter().any(|row| row.title == "slow answer two")
                })
            })
        });
    }

    /// A question from the second workspace waits behind the first.
    fn a_question_waits_behind(&mut self) {
        let (cx, handle, shell) = (&mut *self.live.cx, self.live.handle, &self.live.shell);
        // A turn that wants to write a file in the second workspace, while the
        // first is in front: the permission capability asks, the window announces.
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(1, window, cx));
        })
        .unwrap();
        say(cx, handle, "edit a note in this project");
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(0, window, cx));
        })
        .unwrap();
        wait_until(cx, handle, "the question to be announced", |cx| {
            cx.update(|cx| {
                shell
                    .read(cx)
                    .announcements()
                    .announced()
                    .iter()
                    .any(|notice| matches!(notice.kind, NoticeReason::Question { .. }))
            })
        });
        let asked = cx.update(|cx| {
            shell
                .read(cx)
                .announcements()
                .announced()
                .into_iter()
                .find(|notice| matches!(notice.kind, NoticeReason::Question { .. }))
                .cloned()
                .unwrap()
        });
        assert_eq!(asked.session, 2);
        assert!(
            asked.title.starts_with("coco-mcp-inspector · "),
            "{}",
            asked.title
        );
        assert!(asked.body.starts_with("Create a file? "), "{}", asked.body);
        assert_eq!(self.record.borrow().badge, 1, "one session waits on you");
        assert!(
            !self.second_folder.join("note.txt").exists(),
            "nothing is written before the answer"
        );
        cx.update(|cx| {
            assert_eq!(
                self.second.read(cx).state(),
                lulu_app::directory::SessionActivity::Waiting
            );
            assert_eq!(
                shell.read(cx).sessions().front_index(),
                0,
                "the first stays in front"
            );
        });
    }

    /// Allow once, on the card.
    fn allow_once_on_the_card(&mut self) {
        let (cx, handle, shell) = (&mut *self.live.cx, self.live.handle, &self.live.shell);
        // Allow once, on the card: the question is answered there.
        click(cx_ref(cx), handle_of(handle), "announce-2-allow-once");
        wait_until(
            cx,
            handle,
            "the note to be written and the turn to end",
            |cx| {
                cx.update(|cx| !self.second.read(cx).conversation.running())
                    && self.second_folder.join("note.txt").exists()
            },
        );
        assert_eq!(
            std::fs::read_to_string(self.second_folder.join("note.txt")).unwrap(),
            "from the second workspace\n"
        );
        assert!(
            !self.first_folder.join("note.txt").exists(),
            "the first workspace was not written to"
        );
        assert_eq!(self.record.borrow().badge, 0);
        cx.update(|cx| {
            assert_eq!(
                shell.read(cx).sessions().front_index(),
                0,
                "answering did not switch"
            );
        });
    }

    /// With notifications off, a question is on the sidebar and in the badge only.
    fn with_notifications_off(&mut self) {
        let (cx, handle, shell) = (&mut *self.live.cx, self.live.handle, &self.live.shell);
        let saver = &self.live.saver;
        // Notifications off: a question is still on the sidebar and in the badge,
        // and nothing is posted.
        saver.change(|cfg| cfg.app.notifications = Some(false));
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(1, window, cx));
        })
        .unwrap();
        say(cx, handle, "edit a note once more");
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(0, window, cx));
        })
        .unwrap();
        wait_until(cx, handle, "the second session to wait again", |cx| {
            cx.update(|cx| {
                self.second.read(cx).state() == lulu_app::directory::SessionActivity::Waiting
            })
        });
        assert_eq!(self.record.borrow().badge, 1);
        assert!(
            cx.update(|cx| shell
                .read(cx)
                .announcements()
                .announced()
                .iter()
                .all(|notice| !matches!(notice.kind, NoticeReason::Question { .. }))),
            "notifications are off"
        );
        assert!(self.record.borrow().up.is_empty());
    }

    /// Deny where the question is asked.
    fn deny_where_it_is_asked(&mut self) {
        let (cx, handle, shell) = (&mut *self.live.cx, self.live.handle, &self.live.shell);
        let saver = &self.live.saver;
        // Deny it where it is asked.
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(1, window, cx));
        })
        .unwrap();
        wait_until(cx, handle, "the card", |cx| {
            cx.update_window(handle, |_, window, _| window.try_find("question").is_some())
                .unwrap()
        });
        press(cx_ref(cx), handle_of(handle), "n");
        wait_until(cx, handle, "the denial to settle", |cx| {
            cx.update(|cx| !self.second.read(cx).conversation.running())
        });
        saver.change(|cfg| cfg.app.notifications = Some(true));
    }

    /// A sound only when sound is on.
    fn sound_only_when_on(&mut self) {
        let (cx, handle, shell) = (&mut *self.live.cx, self.live.handle, &self.live.shell);
        let saver = &self.live.saver;
        // Sound is off unless it is on: a card makes none, then one.
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(1, window, cx));
        })
        .unwrap();
        say(cx, handle, "edit a note a third time");
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(0, window, cx));
        })
        .unwrap();
        wait_until(cx, handle, "the question to be announced again", |cx| {
            cx.update(|cx| !shell.read(cx).announcements().announced().is_empty())
        });
        assert_eq!(self.record.borrow().chimes, 0, "sound is off by default");
        click(cx_ref(cx), handle_of(handle), "announce-2-deny");
        wait_until(cx, handle, "the denial", |cx| {
            cx.update(|cx| !self.second.read(cx).conversation.running())
        });
        saver.change(|cfg| cfg.app.sound = Some(true));
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(1, window, cx));
        })
        .unwrap();
        say(cx, handle, "edit a note a third time");
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.switch_to(0, window, cx));
        })
        .unwrap();
        wait_until(cx, handle, "the question, with a sound", |cx| {
            cx.update(|cx| !shell.read(cx).announcements().announced().is_empty())
        });
        assert_eq!(self.record.borrow().chimes, 1, "sound is on");
        click(cx_ref(cx), handle_of(handle), "announce-2-deny");
        wait_until(cx, handle, "the denial", |cx| {
            cx.update(|cx| !self.second.read(cx).conversation.running())
        });
        saver.change(|cfg| cfg.app.sound = Some(false));
    }

    /// Two sessions saved as another process would, both holding the words.
    fn two_saved_sessions_hold_the_words(&mut self) {
        let memory = &self.live.memory;
        let bridge = &self.live.bridge;
        // A saved session found by search opens on an agent of its own, at the
        // turn that holds the words.
        self.cwd = self.second_folder.to_string_lossy().into_owned();
        self.ids = Vec::new();
        for name in ["old-a", "old-b"] {
            let reserved = {
                let memory = Arc::clone(memory);
                let cwd = self.second_folder.clone();
                bridge
                    .block_on_for(crate::live::DEADLINE, async move {
                        memory.reserve_session_id(&cwd).await
                    })
                    .unwrap()
                    .unwrap()
            };
            let messages = vec![
                agent::model::Message::user(format!("{name}: first question")),
                agent::model::Message::assistant_text("The first answer."),
                agent::model::Message::user(format!("{name}: second question")),
                agent::model::Message::assistant_text("Here is the needleword you wanted."),
                agent::model::Message::user(format!("{name}: third question")),
                agent::model::Message::assistant_text("The third answer."),
            ];
            let saving = Arc::clone(memory);
            let (id, cwd) = (reserved.clone(), self.cwd.clone());
            bridge
                .block_on_for(crate::live::DEADLINE, async move {
                    // Saved as another process would: nothing is left held.
                    let saved = saving.save_transcript(&id, &messages, "fake", &cwd).await;
                    saving.let_go_session(&id);
                    saved
                })
                .unwrap()
                .unwrap();
            self.ids.push(reserved);
        }
    }

    /// Search reads the saved transcripts.
    fn search_reads_the_transcripts(&mut self) {
        let (cx, handle, shell) = (&mut *self.live.cx, self.live.handle, &self.live.shell);
        // Searching names the sessions of the open workspaces whose transcripts
        // hold the words.
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.set_query("needleword".to_string(), window, cx);
            });
        })
        .unwrap();
        // The filter waits out the typing before it reads transcripts; the
        // headless clock is moved on by hand.
        cx.advance_clock(Duration::from_millis(300));
        wait_until(cx, handle, "the search to find both", |cx| {
            cx.advance_clock(Duration::from_millis(50));
            cx.update_window(handle, |_, window, _| {
                window.try_find(("result", 0_usize)).is_some()
                    && window.try_find(("result", 1_usize)).is_some()
            })
            .unwrap()
        });
    }

    /// A found session opens on an agent of its own, at its turn; the other has no turn to open.
    fn a_found_session_opens_on_its_own_agent(&mut self) {
        let (cx, handle, shell) = (&mut *self.live.cx, self.live.handle, &self.live.shell);
        let before = cx.update(|cx| shell.read(cx).sessions().count());
        click(cx_ref(cx), handle_of(handle), ("result", 0_usize));
        wait_until(cx, handle, "the found session to open", |cx| {
            cx.update(|cx| {
                shell.read(cx).sessions().count() == before + 1
                    && shell
                        .read(cx)
                        .sessions()
                        .front()
                        .is_some_and(|session_view| {
                            session_view.read(cx).conversation.turns().len() == 3
                        })
            })
        });
        let found = cx.update(|cx| shell.read(cx).sessions().front().cloned().unwrap());
        cx.update(|cx| {
            let session_view = found.read(cx);
            assert!(
                session_view.current.is_some(),
                "it is the saved session, resumed"
            );
            assert!(
                self.ids.contains(session_view.current.as_ref().unwrap()),
                "one of the two that were saved"
            );
            assert_eq!(session_view.folder(), self.second_folder.as_path());
            // Its turns are back, and the one that holds the words is open.
            assert!(session_view
                .conversation
                .turns()
                .iter()
                .all(|turn| turn.done));
        });
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
        let with_turn_open = cx.update(|cx| found.read(cx).transcript.row_count());
        // The match is in the second turn: its message is the fourth row (the
        // saved-session notice, then each turn's message and answer) and the
        // list scrolled to it, so it is in view whatever the window's height.
        let at_match = {
            let users =
                crate::boards::rows_of(cx_ref(cx), handle_of(handle), "user", with_turn_open);
            let top = cx.update(|cx| found.read(cx).transcript.list().read(cx).spot().0);
            (users, top)
        };
        assert!(
            at_match.0.contains(&3),
            "the turn that holds the words is in view: its message among {:?}",
            at_match.0
        );
        assert!(
            at_match.1 <= 3,
            "and it is not scrolled past: the list shows from row {}",
            at_match.1
        );
        // The other, opened from its row in the sidebar, has no turn revealed
        // for it. A saved turn kept no steps, so it has no work for the match to
        // open: both draw the same rows, the one only scrolled to its turn.
        let other = if cx.update(|cx| found.read(cx).current.clone()).as_deref()
            == Some(self.ids[0].as_str())
        {
            self.ids[1].clone()
        } else {
            self.ids[0].clone()
        };
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.open_session(&other, None, window, cx));
        })
        .unwrap();
        wait_until(cx, handle, "the other to open", |cx| {
            cx.update(|cx| {
                shell.read(cx).sessions().count() == before + 2
                    && shell
                        .read(cx)
                        .sessions()
                        .front()
                        .is_some_and(|session_view| {
                            session_view.read(cx).conversation.turns().len() == 3
                        })
            })
        });
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
        let plain = cx.update(|cx| {
            shell
                .read(cx)
                .sessions()
                .front()
                .unwrap()
                .read(cx)
                .transcript
                .row_count()
        });
        assert_eq!(
            with_turn_open, plain,
            "a saved turn has no work to open: {with_turn_open} rows against {plain}"
        );
    }

    /// A saved session's turns have no work row, and its notice is said once.
    fn a_saved_session_has_no_work_rows(&mut self) {
        let (cx, handle, shell) = (&mut *self.live.cx, self.live.handle, &self.live.shell);
        // A session saves your message and the answer only: its turns have no
        // work row where a live one says its steps and time, and the
        // saved-session notice is said once, above them (`sessions.md`).
        let count = cx.update(|cx| {
            shell
                .read(cx)
                .sessions()
                .front()
                .unwrap()
                .read(cx)
                .transcript
                .row_count()
        });
        let works = crate::boards::rows_of(cx_ref(cx), handle_of(handle), "work", count);
        assert!(works.is_empty(), "no steps, no work row: {works:?}");
        let messages = crate::boards::rows_of(cx_ref(cx), handle_of(handle), "user", count);
        assert_eq!(messages.len(), 3, "every message stays: {messages:?}");
        let notices = crate::boards::rows_of(cx_ref(cx), handle_of(handle), "notice", count);
        assert_eq!(notices.len(), 1, "one notice: {notices:?}");
        assert!(notices[0] < messages[0], "above the saved turns");
        assert!(
            cx.update(|cx| {
                let session_view = shell.read(cx).sessions().front().unwrap().read(cx);
                session_view.conversation.turns().iter().all(|turn| {
                    turn.saved
                        && !turn
                            .blocks
                            .iter()
                            .any(|block| matches!(block, agent::turn::Block::System { .. }))
                })
            }),
            "every replayed turn is marked, and none carries a notice of its own"
        );
    }

    /// Asking twice for the same session starts one agent.
    fn asking_twice_starts_one_agent(&mut self) {
        let (cx, handle, shell) = (&mut *self.live.cx, self.live.handle, &self.live.shell);
        let memory = &self.live.memory;
        let bridge = &self.live.bridge;
        // Asking twice for the same thing starts one agent: a double click on a
        // saved row, a repeated `⌘N`. A second agent on one session would save
        // under its id as well, and the store keeps the last save.
        let third = {
            let reserved = {
                let memory = Arc::clone(memory);
                let cwd = self.second_folder.clone();
                bridge
                    .block_on_for(crate::live::DEADLINE, async move {
                        memory.reserve_session_id(&cwd).await
                    })
                    .unwrap()
                    .unwrap()
            };
            let saving = Arc::clone(memory);
            let (id, cwd) = (reserved.clone(), self.cwd.clone());
            bridge
                .block_on_for(crate::live::DEADLINE, async move {
                    let messages = vec![
                        agent::model::Message::user("old-c: a question"),
                        agent::model::Message::assistant_text("An answer."),
                    ];
                    // Saved as another process would: nothing is left held.
                    let saved = saving.save_transcript(&id, &messages, "fake", &cwd).await;
                    saving.let_go_session(&id);
                    saved
                })
                .unwrap()
                .unwrap();
            reserved
        };
        let before = cx.update(|cx| shell.read(cx).sessions().count());
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.open_session(&third, None, window, cx);
                shell.open_session(&third, None, window, cx);
                shell.new_session(self.second_folder.clone(), window, cx);
                shell.new_session(self.second_folder.clone(), window, cx);
            });
        })
        .unwrap();
        wait_until(cx, handle, "the two agents to start", |cx| {
            cx.update(|cx| shell.read(cx).sessions().count() >= before + 2)
        });
        // Time for a second agent to arrive, if one was going to.
        let settled = Instant::now();
        while settled.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(20));
            cx.settle();
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
        }
        cx.update(|cx| {
            let shell = shell.read(cx);
            assert_eq!(
                shell.sessions().count(),
                before + 2,
                "one agent each, not two"
            );
            let on_third = (0..shell.sessions().count())
                .filter(|at| {
                    shell.sessions().session(*at).is_some_and(|session_view| {
                        session_view.read(cx).current.as_deref() == Some(third.as_str())
                    })
                })
                .count();
            assert_eq!(on_third, 1, "the saved session is on one agent");
        });
        // The new empty session is there, in the second workspace.
        let _empty = cx.update(|cx| {
            let shell = shell.read(cx);
            (0..shell.sessions().count())
                .filter_map(|at| shell.sessions().session(at).cloned())
                .find(|session_view| {
                    session_view.read(cx).is_empty()
                        && session_view.read(cx).folder() == self.second_folder.as_path()
                })
                .expect("the new empty session")
        });
    }

    /// What the window keeps between launches is on disk.
    fn what_is_kept_is_on_disk(&mut self) {
        let (cx, handle, shell) = (&mut *self.live.cx, self.live.handle, &self.live.shell);
        let state_path = self.live.state_path.as_path();
        // What the window keeps between launches is on disk: the workspaces, the
        // pane's width, and the sidebar's state.
        let front = cx.update(|cx| shell.read(cx).sessions().front().cloned().unwrap());
        cx.update(|cx| front.update(cx, |session_view, cx| session_view.set_pane_width(600., cx)));
        press(cx_ref(cx), handle_of(handle), "cmd-b");
        assert!(cx.update(|cx| shell.read(cx).dock().is_hidden()));
        cx.update(|cx| shell.update(cx, Shell::keep_now));
        // Written off the window's thread: it is there a moment later.
        wait_until(cx, handle, "the state to be written", |_| {
            WindowState::load(state_path).pane_width == Some(600.)
        });
        let kept = WindowState::load(state_path);
        assert!(
            kept.workspaces.contains(&self.second_folder),
            "the workspaces: {:?}",
            kept.workspaces
        );
        assert!(kept.sidebar_hidden, "the sidebar was hidden");
        assert_eq!(kept.pane_width, Some(600.), "the pane's width");
        press(cx_ref(cx), handle_of(handle), "cmd-b");
        assert!(!cx.update(|cx| shell.read(cx).dock().is_hidden()));
        let size = WindowState {
            size: Some((1300., 840.)),
            ..WindowState::default()
        };
        cx.update(|cx| {
            let options = lulu_app::window_options(cx, &size);
            let Some(gpui_kit::WindowBounds::Windowed(bounds)) = options.window_bounds else {
                unreachable!("the app opens a window, not a full screen one");
            };
            assert_eq!(
                (bounds.size.width.as_f32(), bounds.size.height.as_f32()),
                (1300., 840.),
                "the size it was left at"
            );
        });
    }
}

/// The live part: after the first session has run its turns against the real
/// agent, a second workspace is opened, so a second agent starts in its folder.
/// Both run a turn at once. A turn that asks to write a file in the second
/// workspace while the first is in front is announced, and a press on the
/// card's Allow once answers it through the permission capability: the file
/// is written there and nowhere else. A saved session found by search opens
/// on a new agent at the turn that holds the words, and what the window keeps
/// between launches is on disk.
pub(crate) fn then_two_workspaces(live: &mut LiveWindow<'_>) {
    let mut two = TwoWorkspaces::open(live);
    two.a_turn_in_each_at_once();
    two.a_question_waits_behind();
    two.allow_once_on_the_card();
    two.with_notifications_off();
    two.deny_where_it_is_asked();
    two.sound_only_when_on();
    two.two_saved_sessions_hold_the_words();
    two.search_reads_the_transcripts();
    two.a_found_session_opens_on_its_own_agent();
    two.a_saved_session_has_no_work_rows();
    two.asking_twice_starts_one_agent();
    two.what_is_kept_is_on_disk();
}

pub(crate) fn cx_ref(cx: &mut HeadlessAppContext) -> &mut HeadlessAppContext {
    cx
}

pub(crate) fn handle_of(handle: gpui_kit::AnyWindowHandle) -> WindowHandle<Root> {
    handle.downcast::<Root>().expect("the app's window")
}
