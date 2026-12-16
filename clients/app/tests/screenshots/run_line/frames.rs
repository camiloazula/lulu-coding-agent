//! What the running line costs: frames only while a turn runs, and the live mark's scenes.

use super::*;

/// Draws while a turn runs, over `frames` frames of a display at `hz`: how
/// many times the line, the shell and the session were drawn, how many of
/// the frames drew anything, and the time those frames took. A test window
/// draws itself as it settles what it was told (the tick's notification, the
/// frame the line asked for), so a frame is timed whole: the clock moving
/// on, what it wakes, and the draw that follows.
struct Cost {
    line: u64,
    mark: u64,
    shell: u64,
    session: u64,
    draws: u32,
    spent: Duration,
    worst: Duration,
}

fn cost(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    shell: &Entity<Shell>,
    frames: u32,
    hz: u32,
) -> Cost {
    let line_entity = cx.update(|cx| shell.read(cx).views().run_line().clone());
    let mark_entity = cx.update(|cx| shell.read(cx).views().live_mark().clone());
    let counts = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| {
            (
                line_entity.read(cx).renders(),
                mark_entity.read(cx).renders(),
                shell.read(cx).renders(),
                session_view.read(cx).renders(),
            )
        })
    };
    let before = counts(cx);
    let step = Duration::from_secs(1) / hz;
    let (mut draws, mut spent, mut worst) = (0, Duration::ZERO, Duration::ZERO);
    let mut last = before;
    for _ in 0..frames {
        let began = Instant::now();
        cx.advance_clock(step);
        cx.settle();
        cx.update_window(handle.into(), |_, window, cx| {
            window.simulate_next_frame(cx)
        })
        .unwrap();
        cx.settle();
        let took = began.elapsed();
        let now = counts(cx);
        if now != last {
            draws += 1;
            spent += took;
            worst = worst.max(took);
        }
        last = now;
    }
    Cost {
        line: last.0 - before.0,
        mark: last.1 - before.1,
        shell: last.2 - before.2,
        session: last.3 - before.3,
        draws,
        spent,
        worst,
    }
}

/// How many frames the window asks for once the frame asked for before a
/// change is delivered and drawn: what the line asks for in its new state.
fn asked_after(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) -> usize {
    cx.update_window(handle.into(), |_, window, cx| {
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        window.simulate_next_frame(cx)
    })
    .unwrap()
}

/// A sidebar of sixty saved sessions: what the shell draws again on each of
/// its frames.
fn crowded() -> Vec<lulu_app::sessions::SessionRow> {
    let list: Vec<(String, String, String)> = (0..60)
        .map(|n| {
            (
                format!("s-{n}"),
                format!("Session number {n} about the bridge and the reducer"),
                format!("{}h ago", n + 1),
            )
        })
        .collect();
    let borrowed: Vec<(&str, &str, &str)> = list
        .iter()
        .map(|(id, title, when)| (id.as_str(), title.as_str(), when.as_str()))
        .collect();
    crate::sessions::saved(&borrowed)
}

/// What the line costs while a turn runs, measured on a moving clock over a
/// simulated second at 60 and at 120 Hz, beside the same second with the line
/// held still (the window behind another), where only the 80 ms tick draws:
/// the line and the shell around it are drawn at the display's rate, the
/// session only at the tick. The numbers go to stderr; the test holds the
/// structure, and a ceiling on a frame of a debug build.
pub(crate) fn only_the_line_asks_for_frames(mut cx: HeadlessAppContext) {
    let (handle, session_view, shell) = window(&mut cx, 1440., false, crowded());
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(true, cx)));
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn("how does the progress bar decide red?", cx);
        });
    });
    play(&mut cx, handle, &session_view, reading());
    render(&mut cx, handle);
    assert!(
        cx.update(|cx| session_view.read(cx).attention().is_looking()),
        "in front of the active window"
    );
    assert_eq!(line(&mut cx, handle, &shell).0, RunLineLook::Band);
    assert_eq!(
        asked_after(&mut cx, handle),
        2,
        "running in front of the active window, the line and the critter on it each ask for the next frame"
    );

    for hz in [60, 120] {
        let moving = cost(&mut cx, handle, &session_view, &shell, hz, hz);
        eprintln!(
            "the running line at {hz} Hz, a second: line {} renders, critter {}, shell {}, session {}; {} draws, {:?} in all, worst {:?}",
            moving.line,
            moving.mark,
            moving.shell,
            moving.session,
            moving.draws,
            moving.spent,
            moving.worst
        );
        assert!(
            moving.line + 2 >= u64::from(hz),
            "the line is drawn at the display's rate: {}",
            moving.line
        );
        assert!(
            moving.mark + 2 >= u64::from(hz),
            "so is the critter, a view of its own: {}",
            moving.mark
        );
        assert!(
            moving.session <= 14,
            "the session is drawn at the tick, never at the frame rate: {}",
            moving.session
        );
        // The shell is on the way from the window's root to the line, so it is
        // drawn on each of the line's frames, the sidebar and the strip with it
        // (`app.md` §5, "The ring turns with the window's tick", says why it
        // stays there).
        assert!(
            (u64::from(hz)..=u64::from(hz) + 14).contains(&moving.shell),
            "the shell is drawn once with each of the line's frames and the tick's: {}",
            moving.shell
        );
        // About 2 ms a frame on a debug build, on a Mac or CI's runner; five
        // times that on average is the line gone wrong, not a busy machine.
        // One frame alone can wait on a shared runner (11 ms once on CI's,
        // with 3 ms the mean), so the worst is held to a stall, not to jank.
        let draws = moving.draws.max(1);
        assert!(
            moving.spent / draws < Duration::from_millis(10),
            "a frame of the line, on average: {:?}",
            moving.spent / draws
        );
        assert!(
            moving.worst < Duration::from_millis(50),
            "a frame of the line: {:?}",
            moving.worst
        );
    }

    // Behind another window: the still line, no frames; the tick still draws.
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(false, cx)));
    render(&mut cx, handle);
    assert_eq!(
        line(&mut cx, handle, &shell).0,
        RunLineLook::Still,
        "behind another window"
    );
    let asked = asked_after(&mut cx, handle);
    assert_eq!(asked, 0, "behind another window, no frame is asked for");
    let tick = cost(&mut cx, handle, &session_view, &shell, 120, 120);
    eprintln!(
        "the tick alone, a second: line {} renders, shell {}, session {}; {} draws, {:?} in all, worst {:?}",
        tick.line, tick.shell, tick.session, tick.draws, tick.spent, tick.worst
    );
    assert!(tick.draws <= 14, "only the tick draws: {}", tick.draws);

    // A question: still, full width, no frames, the tick still ticking.
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(true, cx)));
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.apply_events(vec![approval(9, "c2")], cx);
        });
    });
    render(&mut cx, handle);
    assert_eq!(line(&mut cx, handle, &shell).0, RunLineLook::Waiting);
    let asked = asked_after(&mut cx, handle);
    assert_eq!(asked, 0, "a question asks for no frame");

    // A failure on a moving clock: red, and one wake-up set for its end.
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.apply_events(
                vec![
                    AgentEvent::Error {
                        message: "boom".to_string(),
                        source: AgentErrorSource::Run,
                    },
                    AgentEvent::TurnIdle,
                ],
                cx,
            );
        });
    });
    render(&mut cx, handle);
    assert_eq!(line(&mut cx, handle, &shell).0, RunLineLook::Failed);
    let goes_out = cx.update(|cx| session_view.read(cx).ticker().goes_out_at());
    assert!(goes_out.is_some());
    assert_eq!(
        cx.update(|cx| shell.read(cx).views().run_line().read(cx).wakes_at()),
        goes_out,
        "one wake-up, at the failure's end"
    );
    let asked = asked_after(&mut cx, handle);
    assert_eq!(asked, 0, "a failure asks for no frame");
}

/// What the critter on the line drew last, and where its box is.
fn mark(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    shell: &Entity<Shell>,
) -> Option<lulu_app::views::live_mark::ShownPose> {
    render(cx, handle);
    cx.update(|cx| shell.read(cx).views().live_mark().read(cx).shown().cloned())
}

/// One frame of a display at 120 Hz, as the window asks for it.
fn frame(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    cx.advance_clock(Duration::from_millis(8));
    cx.settle();
    cx.update_window(handle.into(), |_, window, cx| {
        window.simulate_next_frame(cx)
    })
    .unwrap();
    cx.settle();
}

/// Feed `events` to the session and say which scene the critter plays.
fn scene_after(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    shell: &Entity<Shell>,
    events: Vec<AgentEvent>,
) -> Scene {
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| session_view.apply_events(events, cx));
    });
    mark(cx, handle, shell).expect("a turn runs").pose.scene
}

fn calling(verb: Option<&str>) -> Vec<AgentEvent> {
    vec![AgentEvent::ToolCalling {
        verb: verb.map(str::to_string),
    }]
}

/// The critter on the running line is 44 px wide in a box of the scene's
/// size, with the word and the time centred on it; each phase of the turn
/// plays its own scene, and a call plays the tool of its verb.
pub(crate) fn the_live_mark_is_the_critter_and_each_phase_plays_its_scene(
    mut cx: HeadlessAppContext,
) {
    let (handle, session_view, shell) = window(&mut cx, 1440., false, crowded());
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(true, cx)));
    assert!(
        mark(&mut cx, handle, &shell).is_none(),
        "no turn, no critter"
    );
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn("how does the progress bar decide red?", cx);
        });
    });
    let shown = mark(&mut cx, handle, &shell).expect("the turn begins reading");
    assert_eq!(shown.pose.scene, Scene::Reading);
    assert!(
        shown.moving,
        "in front of the active window, on a moving clock"
    );

    // The box: the scene's stage, 53.4 by 40.9 px, round a critter 44 px
    // wide; the word and the time are centred on the critter's middle.
    let (slot, line) = cx
        .update_window(handle.into(), |_, window, _| {
            (
                window.find("live-mark").bounds(),
                window.find("liveline").bounds(),
            )
        })
        .unwrap();
    let (width, height) = scene::stage_px();
    assert!((slot.size.width.as_f32() - width).abs() < 0.5, "{slot:?}");
    assert!((slot.size.height.as_f32() - height).abs() < 0.5, "{slot:?}");
    let critter = slot.size.width.as_f32() * scene::MARK_UNITS / scene::STAGE[2];
    assert!(
        (critter - 44.).abs() < 0.5,
        "the critter is 44 px wide: {critter}"
    );
    let middle = slot.origin.y.as_f32() + scene::middle();
    assert!(
        (middle - line.center().y.as_f32()).abs() < 0.5,
        "centred on the critter: {middle} in {line:?}"
    );
    assert!(
        line.size.height.as_f32() > 44.,
        "the line grew for the scene: {line:?}"
    );

    // Each phase picks its scene.
    let mut run = |events| scene_after(&mut cx, handle, &session_view, &shell, events);
    assert_eq!(
        run(vec![thought("The reducer folds events.")]),
        Scene::Thinking
    );
    assert_eq!(
        run(vec![text(" ")]),
        Scene::Working,
        "nothing names the phase"
    );
    assert_eq!(
        run(vec![text("It folds them into blocks.")]),
        Scene::Writing
    );
    assert_eq!(
        run(calling(Some("Search"))),
        Scene::Calling(Prop::Search),
        "a call for a search"
    );
    assert_eq!(run(calling(Some("Fetch"))), Scene::Calling(Prop::Fetch));
    assert_eq!(run(calling(Some("Create"))), Scene::Calling(Prop::Edit));
    assert_eq!(run(calling(Some("Read"))), Scene::Calling(Prop::Read));
    assert_eq!(run(calling(Some("Run"))), Scene::Calling(Prop::Run));
    assert_eq!(
        run(calling(None)),
        Scene::Calling(Prop::Run),
        "a call that says no verb takes the wrench"
    );
    assert_eq!(run(vec![read("c1", "a.rs")]), Scene::Running);
    assert_eq!(run(vec![read_end("c1", 20)]), Scene::Reading);
    assert_eq!(run(vec![AgentEvent::Compacting]), Scene::Compacting);
    assert_eq!(
        run(vec![AgentEvent::HookRunning {
            label: Some("Formatting".to_string()),
        }]),
        Scene::Hook,
        "whatever the plugin calls it"
    );

    // A call with another verb begins its own scene again: the word, and so
    // its age, is the same `Calling`, but the pencil does not come up in a
    // hand that held a page half way through its loop.
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.apply_events(vec![AgentEvent::HookRunning { label: None }], cx);
        });
    });
    scene_after(
        &mut cx,
        handle,
        &session_view,
        &shell,
        calling(Some("Read")),
    );
    std::thread::sleep(Duration::from_millis(400));
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.apply_events(calling(Some("Read")), cx);
        });
    });
    let page = mark(&mut cx, handle, &shell).unwrap().pose;
    assert!(page.at > 0.1, "the page's scene is {} of the way", page.at);
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.apply_events(calling(Some("Edit")), cx);
        });
    });
    let pencil = mark(&mut cx, handle, &shell).unwrap().pose;
    assert_eq!(pencil.scene, Scene::Calling(Prop::Edit));
    assert!(
        pencil.at < 0.05,
        "the pencil's scene begins at its start: {}",
        pencil.at
    );
}

/// The critter moves with the clock, smoothly: the pose a frame draws is the
/// scene's at the phase's age, so two frames a moment apart are two poses.
/// With less motion asked for, on a held clock, behind another window and
/// while a question waits it stands still, and no frame is asked for.
pub(crate) fn the_live_mark_moves_with_the_clock_and_stands_still_without_it(
    mut cx: HeadlessAppContext,
) {
    let (handle, session_view, shell) = window(&mut cx, 1440., false, crowded());
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(true, cx)));
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn("how does the progress bar decide red?", cx);
        });
    });
    let first = mark(&mut cx, handle, &shell).unwrap();
    assert!(first.moving);
    std::thread::sleep(Duration::from_millis(200));
    frame(&mut cx, handle);
    let second = mark(&mut cx, handle, &shell).unwrap();
    assert!(second.moving);
    assert!(
        second.pose.at > first.pose.at,
        "the loop moved on: {} to {}",
        first.pose.at,
        second.pose.at
    );
    assert_ne!(
        first.pose.layers, second.pose.layers,
        "and so did the critter"
    );
    assert_eq!(
        second.pose,
        scene::at_position(Scene::Reading, second.pose.at),
        "a pose is the scene's at a time, nothing else"
    );

    // Less motion asked for: the scene's still frame, and no frame asked for.
    cx.update(|cx| cx.set_reduce_motion(true));
    let calm = mark(&mut cx, handle, &shell).unwrap();
    assert!(!calm.moving);
    assert_eq!(calm.pose, scene::pose(Scene::Reading, None));
    assert_eq!(asked_after(&mut cx, handle), 0, "no frame for the critter");
    std::thread::sleep(Duration::from_millis(200));
    frame(&mut cx, handle);
    assert_eq!(
        mark(&mut cx, handle, &shell).unwrap().pose,
        calm.pose,
        "it stays where it was"
    );
    // A call's tool is in the box on the still frame.
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.apply_events(calling(Some("Fetch")), cx);
        });
    });
    let tool = mark(&mut cx, handle, &shell).unwrap();
    let names: Vec<_> = tool.pose.layers.iter().map(|layer| layer.name).collect();
    assert!(names.contains(&"tool:Fetch"), "{names:?}");
    assert_eq!(
        names
            .iter()
            .filter(|name| name.starts_with("tool:"))
            .count(),
        1
    );
    cx.update(|cx| cx.set_reduce_motion(false));
    assert!(
        mark(&mut cx, handle, &shell).unwrap().moving,
        "and moves again"
    );

    // The window behind another stands still too, and a question takes the
    // line's place and the critter with it.
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(false, cx)));
    let behind = mark(&mut cx, handle, &shell).unwrap();
    assert!(!behind.moving, "behind another window");
    assert_eq!(asked_after(&mut cx, handle), 0);
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(true, cx)));
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.apply_events(vec![approval(9, "c2")], cx);
        });
    });
    assert!(
        mark(&mut cx, handle, &shell).is_none(),
        "a question gives the line's place to its card"
    );
    assert!(
        !cx.update_window(handle.into(), |_, window, _| window
            .try_find("live-mark")
            .is_some())
            .unwrap(),
        "no box for the critter"
    );

    // A held clock: the still frame, whatever the window.
    let (handle, session_view, shell) = window(&mut cx, 1440., true, Vec::new());
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(true, cx)));
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn("hold on", cx);
        });
    });
    let held = mark(&mut cx, handle, &shell).unwrap();
    assert!(!held.moving, "a held clock");
    assert_eq!(held.pose, scene::pose(Scene::Reading, None));
    assert_eq!(asked_after(&mut cx, handle), 0);

    // On a held clock, where nothing else draws the session, a critter standing still is painted again when the session lays its
    // box out somewhere else without telling the view (a view inside the
    // session was notified, not the session): and not when it is laid out
    // where the critter was painted.
    let slot = cx.update(|cx| session_view.read(cx).live_slot());
    let at = slot.peek().expect("the line is drawn");
    let mark_view = cx.update(|cx| shell.read(cx).views().live_mark().clone());
    // The view is told it has to paint again by a notify to it.
    let told = std::rc::Rc::new(std::cell::Cell::new(0_u32));
    let counter = told.clone();
    let _watch = cx.update(|cx| cx.observe(&mark_view, move |_, _| counter.set(counter.get() + 1)));
    cx.update(|cx| slot.place(at, cx));
    cx.settle();
    assert_eq!(told.get(), 0, "the same place: nothing to paint again");
    let mut moved = at;
    moved.origin.y += px(30.);
    cx.update(|cx| slot.place(moved, cx));
    cx.settle();
    render(&mut cx, handle);
    cx.settle();
    assert_eq!(told.get(), 1, "another place: the critter is painted again");
}
