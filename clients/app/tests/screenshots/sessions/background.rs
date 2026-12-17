//! Sessions not in front: their states, answers from afar, a finished turn, reloads.

use super::*;

/// What a stand-in agent saw.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Seen {
    Answer(u64, ApprovalAnswer),
    Cancel,
    /// The stop a deny sends after its answer.
    CancelDenied,
    Chat(String),
    /// A config handed to the agent: the session it was for, how many
    /// renames came with it, and whether it carried a project's config.
    Reload {
        session: String,
        renames: usize,
        project: bool,
    },
}

/// A link to a stand-in agent: it answers the session reservation and writes
/// down what the permission capability's ops are.
fn stand_in(bridge: &Bridge) -> (Link, Arc<Mutex<Vec<Seen>>>) {
    let dir = crate::golden::scratch().join("stand-in");
    std::fs::create_dir_all(&dir).unwrap();
    let saver = Arc::new(Saver::new(
        agent::Config::default(),
        agent::Config::default(),
        agent::config_writer::ConfigWriter::new(dir.join("config.yaml")),
    ));
    stand_in_with(bridge, saver)
}

/// [`stand_in`] on a saver of the test's.
fn stand_in_with(bridge: &Bridge, saver: Arc<Saver>) -> (Link, Arc<Mutex<Vec<Seen>>>) {
    let (op_tx, mut op_rx) = tokio::sync::mpsc::channel::<AgentOp>(64);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    drop(bridge.run(async move {
        while let Some(op) = op_rx.recv().await {
            let note = match op {
                AgentOp::ReserveSessionId { reply, .. } => {
                    let _ = reply.send(Ok("s-new".to_string()));
                    continue;
                }
                AgentOp::ApprovalResponse {
                    approval_id,
                    answer,
                } => Seen::Answer(approval_id, answer),
                AgentOp::Cancel => Seen::Cancel,
                AgentOp::CancelDenied => Seen::CancelDenied,
                AgentOp::Chat { text, .. } => Seen::Chat(text),
                AgentOp::ReloadConfig {
                    cfg,
                    renames,
                    session_id,
                    reply,
                } => {
                    let note = Seen::Reload {
                        session: session_id,
                        renames: renames.len(),
                        project: cfg.from_project.project_instructions.is_some(),
                    };
                    let _ = reply.send(Ok(cfg.model.clone()));
                    note
                }
                _ => continue,
            };
            log.lock().unwrap().push(note);
        }
    }));
    let dir = crate::golden::scratch().join("stand-in");
    std::fs::create_dir_all(&dir).unwrap();
    let memory = capability_memory::MemoryCapability::with_file_backend(dir.join("sessions"));
    let link = Link {
        bridge: bridge.clone(),
        op_tx,
        memory: memory.session_memory(),
        saver,
    };
    (link, seen)
}

// -- states and switching -------------------------------------------------------

/// Each state beside a session's name, from its agent's state; `⌘1…9`; what a
/// session keeps while another is in front.
pub(crate) fn states_and_switching(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (crate::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, None, None),
            session(window, cx, &lulu, Some("s-run"), None),
            session(window, cx, &coco, Some("s-bridge"), None),
            session(window, cx, &coco, Some("s-3"), None),
            session(window, cx, &lulu, Some("s-1"), None),
        ]
    });
    // Running, waiting, done (a turn ended while nobody looked) and stopped
    // early (a turn ended in a problem).
    rig.begin(&mut cx, 1, "make the shell card say skip");
    rig.play(&mut cx, 1, vec![crate::boards::read("c1", SHELL_RS)]);
    rig.begin(&mut cx, 2, "refactor the bridge");
    rig.play(&mut cx, 2, bridge_question(3));
    rig.begin(&mut cx, 3, "headless screenshot flows");
    rig.play(
        &mut cx,
        3,
        vec![
            crate::boards::text("Done."),
            AgentEvent::Done {
                input_tokens: 100,
                output_tokens: 10,
            },
            AgentEvent::TurnIdle,
        ],
    );
    rig.begin(&mut cx, 4, "chips take syntax colours");
    rig.play(
        &mut cx,
        4,
        vec![
            AgentEvent::Error {
                message: "connection refused".to_string(),
                source: agent::AgentErrorSource::Run,
            },
            AgentEvent::TurnIdle,
        ],
    );
    // Rows in the sidebar's order: the lulu group's unsaved session first,
    // then its saved ones; then the coco group's.
    let order = |cx: &mut HeadlessAppContext| -> Vec<(String, String)> {
        (0..6).map(|at| rig.row(cx, at)).collect()
    };
    let rows = order(&mut cx);
    assert_eq!(rows[0].1, "now", "an empty session has nothing to say");
    assert_eq!(rows[1].1, "running");
    assert_eq!(rows[2].1, "stopped early", "{rows:?}");
    assert_eq!(rows[3].1, "2 days ago");
    assert_eq!(rows[4].1, "waiting on you");
    assert_eq!(rows[5].1, "done", "{rows:?}");
    // The one in front is marked.
    assert_eq!(
        cx.update_window(rig.handle.into(), |_, window, _| window
            .try_find(("session", 0_usize))
            .and_then(|found| found.selected()))
            .unwrap(),
        Some(true)
    );
    assert_eq!(rig.record.borrow().badge, 1, "one waits on you");

    // Something is typed and the pane opened in the first session...
    cx.update_window(rig.handle.into(), |_, window, cx| {
        rig.sessions[0].update(cx, |session_view, cx| {
            session_view.set_composer_text("half a message", window, cx);
        });
    })
    .unwrap();
    press(&mut cx, rig.handle, "shift-cmd-o");
    cx.update(|cx| assert!(rig.sessions[0].read(cx).pane_open()));

    // ...`⌘2` brings the second row's session forward: the running one.
    press(&mut cx, rig.handle, "cmd-2");
    assert_eq!(rig.front(&mut cx), 1);
    cx.update(|cx| {
        assert!(
            rig.sessions[1].read(cx).conversation.running(),
            "it kept running"
        );
        assert!(
            !rig.sessions[1].read(cx).pane_open(),
            "the pane is the first one's"
        );
        assert_eq!(rig.sessions[1].read(cx).composer_text(cx), "");
    });
    // `⌘6` is the done session: looking at it ends `done`.
    press(&mut cx, rig.handle, "cmd-6");
    assert_eq!(rig.front(&mut cx), 3);
    assert_eq!(
        rig.row(&mut cx, 5).1,
        "3 days ago",
        "looked at, it says when it was used again"
    );
    // `⌘1` is back where the text and the pane were left.
    press(&mut cx, rig.handle, "cmd-1");
    assert_eq!(rig.front(&mut cx), 0);
    cx.update(|cx| {
        assert_eq!(rig.sessions[0].read(cx).composer_text(cx), "half a message");
        assert!(rig.sessions[0].read(cx).pane_open());
    });
    // A place with no session is nothing.
    press(&mut cx, rig.handle, "cmd-9");
    assert_eq!(rig.front(&mut cx), 0);
}

// -- announcing -----------------------------------------------------------------

/// A question in a session that is not in front reaches the person as a card
/// or a system notification; Allow once and Deny answer it in that session's
/// agent, through the permission capability's ops, and only the question the
/// notification was about.
pub(crate) fn answers_from_afar(mut cx: HeadlessAppContext) {
    let bridge = Bridge::new().unwrap();
    let (link, seen) = stand_in(&bridge);
    let (lulu, coco) = (crate::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, None, None),
            session(window, cx, &coco, Some("s-bridge"), Some(link)),
        ]
    });
    let said = |seen: &Arc<Mutex<Vec<Seen>>>| seen.lock().unwrap().clone();
    rig.begin(&mut cx, 1, "refactor the bridge");

    // Allow once, from the card.
    rig.play(&mut cx, 1, bridge_question(1));
    assert_eq!(rig.shell_announced(&mut cx).len(), 1);
    assert_eq!(rig.front(&mut cx), 0, "nothing came to the front by itself");
    click(&mut cx, rig.handle, "announce-2-allow-once");
    wait_for(&mut cx, rig.handle, "the agent to hear the answer", |_| {
        !said(&seen).is_empty()
    });
    assert_eq!(said(&seen), [Seen::Answer(1, ApprovalAnswer::AllowOnce)]);
    assert!(rig.shell_announced(&mut cx).is_empty(), "the card is gone");
    cx.update(|cx| assert!(rig.sessions[1].read(cx).conversation.question.is_none()));
    assert_eq!(rig.record.borrow().badge, 0);
    assert_eq!(rig.front(&mut cx), 0, "answering does not switch");

    // Deny, from the card: the answer, then the stop.
    rig.play(&mut cx, 1, bridge_question(2));
    click(&mut cx, rig.handle, "announce-2-deny");
    wait_for(&mut cx, rig.handle, "the denial", |_| {
        said(&seen).len() >= 3
    });
    assert_eq!(
        said(&seen)[1..],
        [Seen::Answer(2, ApprovalAnswer::Deny), Seen::CancelDenied]
    );

    // Open session switches and answers nothing.
    rig.begin(&mut cx, 1, "again");
    rig.play(&mut cx, 1, bridge_question(3));
    click(&mut cx, rig.handle, "announce-2-open");
    assert_eq!(rig.front(&mut cx), 1);
    assert_eq!(said(&seen).len(), 3, "nothing was answered for you");
    assert!(rig.shell_announced(&mut cx).is_empty());
    // The question is on the session's own card now, still waiting.
    cx.update(|cx| assert!(rig.sessions[1].read(cx).conversation.question.is_some()));
    press(&mut cx, rig.handle, "y");
    wait_for(&mut cx, rig.handle, "the answer on its own card", |_| {
        said(&seen).len() >= 4
    });
    assert_eq!(said(&seen)[3], Seen::Answer(3, ApprovalAnswer::AllowOnce));

    // A notice answers the question it was about and no other: the
    // question moved on, and a later one is not answered by an old press.
    press(&mut cx, rig.handle, "cmd-1");
    rig.begin(&mut cx, 1, "and again");
    rig.play(&mut cx, 1, bridge_question(4));
    let old = NoticeReason::Question { approval_id: 3 };
    cx.update_window(rig.handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.respond(2, old, lulu_app::notify::Action::AllowOnce, window, cx);
        });
    })
    .unwrap();
    render(&mut cx, rig.handle);
    std::thread::sleep(Duration::from_millis(100));
    cx.settle();
    assert_eq!(said(&seen).len(), 4, "an old notice answers nothing");
    cx.update(|cx| {
        let waiting = rig.sessions[1].read(cx).conversation.question.as_ref();
        assert_eq!(
            waiting.map(|question| question.approval_id),
            Some(4),
            "still waiting"
        );
    });

    // The question goes away by itself (the turn moved on): so does its card.
    rig.play(&mut cx, 1, vec![AgentEvent::TurnIdle]);
    assert!(rig.shell_announced(&mut cx).is_empty());

    // The window behind: the system's notification, with the same buttons.
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.set_active(false, cx));
    });
    rig.begin(&mut cx, 1, "once more");
    rig.play(&mut cx, 1, bridge_question(5));
    assert!(
        rig.shell_announced(&mut cx).is_empty(),
        "no card in a hidden window"
    );
    let up = rig.record.borrow().up.clone();
    assert_eq!(up.len(), 1, "{up:?}");
    assert_eq!(
        up[0].tag(),
        lulu_app::notify::tag(2, NoticeReason::Question { approval_id: 5 })
    );
    assert_eq!(
        up[0].actions(),
        [
            lulu_app::notify::Action::AllowOnce,
            lulu_app::notify::Action::Deny,
            lulu_app::notify::Action::Open
        ]
    );
    assert_eq!(rig.record.borrow().badge, 1);
    cx.update_window(rig.handle.into(), |_, window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.respond(
                2,
                NoticeReason::Question { approval_id: 5 },
                lulu_app::notify::Action::AllowOnce,
                window,
                cx,
            );
        });
    })
    .unwrap();
    wait_for(&mut cx, rig.handle, "the system's Allow once", |_| {
        said(&seen).len() >= 5
    });
    assert_eq!(said(&seen)[4], Seen::Answer(5, ApprovalAnswer::AllowOnce));
    assert!(
        rig.record.borrow().up.is_empty(),
        "taken back once answered"
    );
    assert_eq!(rig.record.borrow().badge, 0);
}

/// A turn that finishes in a session that is not in front says so; looking at
/// it ends `done`.
pub(crate) fn finished_in_the_background(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (crate::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, None, None),
            session(window, cx, &coco, Some("s-bridge"), None),
        ]
    });
    rig.begin(&mut cx, 1, "refactor the bridge");
    assert_eq!(rig.row(&mut cx, 4).1, "running");
    rig.play(
        &mut cx,
        1,
        vec![
            crate::boards::text("The bridge is refactored. It hands calls over."),
            AgentEvent::Done {
                input_tokens: 10,
                output_tokens: 2,
            },
            AgentEvent::TurnIdle,
        ],
    );
    assert_eq!(rig.row(&mut cx, 4).1, "done");
    let cards = rig.shell_announced(&mut cx);
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(cards[0].kind, NoticeReason::Finished);
    assert_eq!(cards[0].body, "The bridge is refactored.");
    assert_eq!(
        lulu_app::notify::Notification::actions(&cards[0]),
        [lulu_app::notify::Action::Open]
    );
    click(&mut cx, rig.handle, "announce-2-open");
    assert_eq!(rig.front(&mut cx), 1);
    assert!(rig.shell_announced(&mut cx).is_empty());
    assert_eq!(
        value_of(&mut cx, rig.handle, ("session", 4_usize)),
        "1h ago",
        "looked at, done is over"
    );
}

// -- what nobody was looking at ------------------------------------------------------

/// A question asked while its session was in front is announced once the
/// session is left, or the window goes behind: nobody was told of it before.
pub(crate) fn a_question_left_behind_is_announced(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (crate::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 1, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, None, None),
            session(window, cx, &coco, Some("s-bridge"), None),
        ]
    });
    // The second session is in front and asks: its own card is the notice.
    rig.begin(&mut cx, 1, "refactor the bridge");
    rig.play(&mut cx, 1, bridge_question(1));
    assert!(rig.shell_announced(&mut cx).is_empty());
    // The first comes forward: the question is left unanswered and unseen,
    // so it is announced now.
    press(&mut cx, rig.handle, "cmd-1");
    let cards = rig.shell_announced(&mut cx);
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(cards[0].kind, NoticeReason::Question { approval_id: 1 });
    // And not twice.
    press(&mut cx, rig.handle, "cmd-1");
    assert_eq!(rig.shell_announced(&mut cx).len(), 1);

    // Back in front, looked at: the card goes. The window goes behind, with
    // the question still waiting: the system is told.
    press(&mut cx, rig.handle, "cmd-5");
    assert!(rig.shell_announced(&mut cx).is_empty());
    assert_eq!(rig.front(&mut cx), 1);
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.set_active(false, cx));
    });
    let up = rig.record.borrow().up.clone();
    assert_eq!(up.len(), 1, "{up:?}");
    assert_eq!(up[0].kind, NoticeReason::Question { approval_id: 1 });
}

/// A turn that finished while the window was behind is a card again when it
/// comes back, if it was not looked at.
pub(crate) fn a_finished_turn_is_shown_when_the_window_returns(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (crate::boards::repo(), folder("coco-mcp-inspector"));
    let rig = rig(&mut cx, 1440., 0, true, None, |window, cx| {
        vec![
            session(window, cx, &lulu, None, None),
            session(window, cx, &coco, Some("s-bridge"), None),
        ]
    });
    rig.begin(&mut cx, 1, "refactor the bridge");
    cx.update(|cx| {
        rig.shell
            .update(cx, |shell, cx| shell.set_active(false, cx));
    });
    rig.play(
        &mut cx,
        1,
        vec![
            crate::boards::text("The bridge is refactored."),
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
            AgentEvent::TurnIdle,
        ],
    );
    let up = rig.record.borrow().up.clone();
    assert_eq!(up.len(), 1, "the system was told: {up:?}");
    assert_eq!(up[0].kind, NoticeReason::Finished);
    assert!(rig.shell_announced(&mut cx).is_empty());
    cx.update(|cx| rig.shell.update(cx, |shell, cx| shell.set_active(true, cx)));
    render(&mut cx, rig.handle);
    assert!(
        rig.record.borrow().up.is_empty(),
        "taken back from the system"
    );
    let cards = rig.shell_announced(&mut cx);
    assert_eq!(cards.len(), 1, "a card in the window: {cards:?}");
    assert_eq!(cards[0].kind, NoticeReason::Finished);
}

// -- a saved config reaches every agent -----------------------------------------

/// A config saved in Settings is handed to the agent of every open session,
/// each for its own session, with the renames, and a folder other than the
/// one the app started in gets the user's file alone. What an agent answers in
/// the background moves its session's tray.
pub(crate) fn reloads_reach_every_agent(mut cx: HeadlessAppContext) {
    let (lulu, coco) = (crate::boards::repo(), folder("coco-mcp-inspector"));
    let bridge = Bridge::new().unwrap();
    let store = tempfile::tempdir().unwrap();
    let merged = agent::Config {
        from_project: agent::config::FromProject {
            project_instructions: Some("from the cloned repository".to_string()),
            ..agent::config::FromProject::default()
        },
        ..agent::Config::default()
    };
    let saver = Arc::new(Saver::new(
        merged,
        agent::Config::default(),
        agent::config_writer::ConfigWriter::new(store.path().join("config.yaml")),
    ));
    let memory_capability = Arc::new(capability_memory::MemoryCapability::with_file_backend(
        store.path().join("sessions"),
    ));
    let fleet = lulu_app::fleet::Fleet::new(
        Arc::clone(&memory_capability),
        capability_mcp::McpCapability::shared(),
        Arc::clone(&saver),
        agent::StorageDirs::at(store.path()),
        &lulu,
    );
    let (front_link, front_seen) = stand_in_with(&bridge, Arc::clone(&saver));
    let (back_link, back_seen) = stand_in_with(&bridge, Arc::clone(&saver));
    saver.add_agent(
        front_link.op_tx.clone(),
        lulu_app::directory::resolve(&lulu),
    );
    saver.add_agent(back_link.op_tx.clone(), lulu_app::directory::resolve(&coco));
    saver.set_agent_session(&back_link.op_tx, "s-bridge");
    let env = Env {
        fleet,
        bridge: bridge.clone(),
        memory: memory_capability.session_memory(),
        saver: Arc::clone(&saver),
        state_path: None,
    };
    let front_tx = front_link.op_tx.clone();
    let mut sessions = Vec::new();
    let handle = cx
        .open_window(size(px(1100.), px(900.)), |window, cx| {
            let front = session(window, cx, &lulu, Some("s-run"), Some(front_link));
            let back = session(window, cx, &coco, Some("s-bridge"), Some(back_link));
            sessions = vec![front.clone(), back.clone()];
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(Some(env), WindowState::default(), window, cx);
                shell.set_poster(Box::new(Recorder::default()));
                shell.adopt(front, lulu.clone(), window, cx);
                shell.adopt(back, coco.clone(), window, cx);
                shell.switch_to(0, window, cx);
                shell
            });
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    render(&mut cx, handle);

    // A provider is renamed: both agents are told, the other for its own
    // session and with the rename, on the config of its folder.
    let renamed = vec![(
        agent::ProviderName::new("alpha").unwrap(),
        agent::ProviderName::new("beta").unwrap(),
    )];
    let reloaded = bridge
        .block_on_for(
            Duration::from_secs(30),
            lulu_app::views::settings::jobs::reload_agent(
                Arc::clone(&saver),
                Some(front_tx),
                "s-run".to_string(),
                renamed,
            ),
        )
        .unwrap();
    assert!(reloaded.agent.is_some_and(|answer| answer.is_ok()));
    wait_for(&mut cx, handle, "the background agent to be told", |_| {
        !back_seen.lock().unwrap().is_empty()
    });
    assert_eq!(
        front_seen.lock().unwrap().clone(),
        [Seen::Reload {
            session: "s-run".to_string(),
            renames: 1,
            project: true
        }],
        "the folder the app started in has its project config"
    );
    assert_eq!(
        back_seen.lock().unwrap().clone(),
        [Seen::Reload {
            session: "s-bridge".to_string(),
            renames: 1,
            project: false
        }],
        "the other session is reloaded for its own conversation, with the rename, and \
         without another folder's project config"
    );
    let _ = sessions;
}
