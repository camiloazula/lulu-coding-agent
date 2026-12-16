//! Long turns: what a frame of three hundred nodes or forty turns builds, and the keys.

use super::*;

/// A turn of three hundred nodes on the plane: what a frame of it costs as
/// the reader pans it, with only the cards on screen built.
/// What it measures is written to stderr.
pub(crate) fn three_hundred_nodes(mut cx: HeadlessAppContext) {
    let mut session_view = None;
    let handle = open(&mut cx, 1440., repo(), &mut session_view);
    let session_view = session_view.unwrap();
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn("run them one by one", cx);
        });
    });
    let mut events = Vec::new();
    for n in 1..=149u32 {
        let id = format!("s{n}");
        events.push(request(n));
        events.push(answered(n, 1_000 + n, 20, 0, 100));
        events.push(read(&id, &format!("src/module_{n}.rs")));
        events.push(read_end(&id, 120));
    }
    events.push(request(150));
    events.push(text("Read them all."));
    events.push(answered(150, 2_000, 30, 0, 100));
    events.extend(done(160_000, 3_000));
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| session_view.apply_events(events, cx));
    });
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Trace, cx);
        });
    });
    let nodes = cx.update(|cx| {
        session_view
            .read(cx)
            .conversation
            .trace()
            .turns
            .iter()
            .map(|turn| {
                turn.nodes
                    .iter()
                    .filter(|node| node.inside.is_none())
                    .count()
            })
            .sum::<usize>()
    });
    assert!(nodes >= 300, "{nodes} nodes");
    let frame = |cx: &mut HeadlessAppContext| {
        let began = Instant::now();
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        began.elapsed()
    };
    let first = frame(&mut cx);
    let mut worst = Duration::ZERO;
    let mut total = Duration::ZERO;
    for step in 0..10 {
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| {
                session_view.pan_trace(0., if step < 5 { 400. } else { -400. }, cx);
            });
        });
        let spent = frame(&mut cx);
        worst = worst.max(spent);
        total += spent;
    }
    eprintln!(
        "{nodes} nodes on the Trace plane: first frame {first:?}, a pan's frame mean {:?}, worst {worst:?}",
        total / 10
    );
    assert_only_the_view_is_built(&mut cx, handle, &session_view);
    assert!(
        total / 10 < FRAME_LIMIT,
        "a frame of {nodes} nodes takes {:?}",
        total / 10
    );
}

/// The most a frame of the plane may take on average in these measures. A
/// debug build draws one of forty turns in under 2 ms with only what is on
/// screen built (36 ms when every node was), the gate's instrumented build
/// in a few times that: past this, the plane builds or reads far more than
/// the view shows.
const FRAME_LIMIT: Duration = Duration::from_millis(25);

/// The cards built are the ones on screen, a few dozen of the plane's, and
/// every one of them is there.
fn assert_only_the_view_is_built(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    type Key = (&'static str, usize);
    let (all, shown) = cx.update(|cx| {
        let state = session_view.read(cx).trace_state();
        let plane = state.plane().unwrap();
        let shown = state.shown().unwrap();
        let id = |id: NodeId| usize::try_from(id.0).unwrap();
        // Each element the plane would build, by its id, and whether it is
        // one of the shown.
        let mut all: Vec<(Key, bool)> = Vec::new();
        for (at, frame) in plane.frames.iter().enumerate() {
            all.push((("trace-frame", frame.turn), shown.frames.contains(&at)));
        }
        for (at, node) in plane.nodes.iter().enumerate() {
            all.push((("trace-node", id(node.id)), shown.nodes.contains(&at)));
        }
        for (at, chip) in plane.waits.iter().enumerate() {
            all.push((("trace-wait", id(chip.ids[0])), shown.waits.contains(&at)));
        }
        for (at, chip) in plane.asides.iter().enumerate() {
            all.push((("trace-aside", id(chip.ids[0])), shown.asides.contains(&at)));
        }
        (all, shown)
    });
    let mut built = 0;
    for (key, on_screen) in &all {
        let there = has(cx, handle, *key);
        assert_eq!(there, *on_screen, "{key:?}: built only when shown");
        built += usize::from(there);
    }
    eprintln!(
        "{built} of {} elements built: {} frames, {} cards, {} waits, {} asides",
        all.len(),
        shown.frames.len(),
        shown.nodes.len(),
        shown.waits.len(),
        shown.asides.len()
    );
    assert!(
        built > 0 && built <= 80,
        "{built} of {} elements built",
        all.len()
    );
}

/// Forty turns of thirty nodes in a window 1440 px wide, all ended, each with a slow
/// hook aside its first row.
fn forty_turns(cx: &mut HeadlessAppContext) -> (WindowHandle<Root>, Entity<SessionView>) {
    let mut session_view = None;
    let handle = open(cx, 1440., repo(), &mut session_view);
    let session_view = session_view.unwrap();
    for turn in 0..40u32 {
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| {
                session_view.begin_turn(&format!("turn {turn}"), cx);
            });
        });
        let mut events = vec![
            AgentEvent::HookRunning {
                label: Some(format!("hook {turn}")),
            },
            AgentEvent::HookRunning { label: None },
        ];
        for n in 1..=14u32 {
            let id = format!("t{turn}-{n}");
            events.push(request(n));
            events.push(answered(n, 1_000 + n, 20, 0, 100));
            events.push(read(&id, &format!("src/module_{n}.rs")));
            events.push(read_end(&id, 120));
        }
        events.push(request(15));
        events.push(text("Read them."));
        events.push(answered(15, 2_000, 30, 0, 100));
        events.extend(done(16_000, 300));
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| session_view.apply_events(events, cx));
        });
    }
    (handle, session_view)
}

/// Forty turns of thirty nodes, all ended, the session idle: what a frame of
/// the plane costs as the reader pans it. What it measures is written to
/// stderr.
pub(crate) fn forty_turns_idle(mut cx: HeadlessAppContext) {
    let (handle, session_view) = forty_turns(&mut cx);
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Trace, cx);
        });
    });
    let frame = |cx: &mut HeadlessAppContext| {
        let began = Instant::now();
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        began.elapsed()
    };
    let first = frame(&mut cx);
    let mut worst = Duration::ZERO;
    let mut total = Duration::ZERO;
    for step in 0..10 {
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| {
                session_view.pan_trace(0., if step < 5 { 400. } else { -400. }, cx);
            });
        });
        let spent = frame(&mut cx);
        worst = worst.max(spent);
        total += spent;
    }
    eprintln!(
        "40 turns idle on the Trace plane: first frame {first:?}, a pan's frame mean {:?}, worst {worst:?}",
        total / 10
    );
    assert_only_the_view_is_built(&mut cx, handle, &session_view);
    assert!(
        total / 10 < FRAME_LIMIT,
        "a pan's frame of 40 turns takes {:?}",
        total / 10
    );
}

/// Forty turns of thirty nodes that ended, and a forty-first that runs: what
/// a tick of the window costs on the plane while the turn runs (the turns
/// that ended are read and laid out once, the running one at each tick).
/// What it measures is written to stderr.
pub(crate) fn a_running_turn_after_forty(mut cx: HeadlessAppContext) {
    let build = Instant::now();
    let (handle, session_view) = forty_turns(&mut cx);
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn("and one more", cx);
        });
    });
    let mut events = vec![request(1), answered(1, 1_000, 20, 0, 100)];
    events.push(read("live-a", "src/lib.rs"));
    events.push(read_end("live-a", 10));
    events.push(request(2));
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| session_view.apply_events(events, cx));
    });
    eprintln!("41 turns applied in {:?}", build.elapsed());
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Trace, cx);
        });
    });
    let nodes = cx.update(|cx| {
        session_view
            .read(cx)
            .conversation
            .trace()
            .turns
            .iter()
            .map(|turn| {
                turn.nodes
                    .iter()
                    .filter(|node| node.inside.is_none())
                    .count()
            })
            .sum::<usize>()
    });
    assert!(nodes >= 1_200, "{nodes} nodes");
    let frame = |cx: &mut HeadlessAppContext| {
        let began = Instant::now();
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        began.elapsed()
    };
    let first = frame(&mut cx);
    let mut worst = Duration::ZERO;
    let mut total = Duration::ZERO;
    for _ in 0..10 {
        // A tick of the window while the turn runs: its clock moves on.
        cx.update(|cx| {
            session_view.update(cx, |session_view, _| {
                session_view.advance_clock(Duration::from_millis(80));
            });
        });
        let spent = frame(&mut cx);
        worst = worst.max(spent);
        total += spent;
    }
    cx.update(|cx| assert!(session_view.read(cx).conversation.running()));
    // What the plane reads at each tick (the running turn) against what it
    // would read without keeping the turns that ended (all of them).
    let (whole, one) = cx.update(|cx| {
        let conversation = &session_view.read(cx).conversation;
        let began = Instant::now();
        let _ = conversation.trace();
        let whole = began.elapsed();
        let began = Instant::now();
        let _ = conversation.trace_turn(40);
        (whole, began.elapsed())
    });
    eprintln!("reading the whole trace: {whole:?}; the running turn alone: {one:?}");
    eprintln!(
        "{nodes} nodes in 41 turns, the last running: first frame {first:?}, a tick's frame mean {:?}, worst {worst:?}",
        total / 10
    );
    assert_only_the_view_is_built(&mut cx, handle, &session_view);
    assert!(
        total / 10 < FRAME_LIMIT,
        "a tick of {nodes} nodes takes {:?}",
        total / 10
    );
}

/// The text in the composer.
pub(crate) fn draft(cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>) -> String {
    cx.update(|cx| session_view.read(cx).composer_text(cx))
}

/// A session of three turns that ended, half a message typed in the
/// composer (which has the keyboard), on the Trace view.
fn typed_session(cx: &mut HeadlessAppContext) -> (WindowHandle<Root>, Entity<SessionView>) {
    let mut session_view = None;
    let handle = open(cx, 1440., repo(), &mut session_view);
    let session_view = session_view.unwrap();
    for (prompt, beats) in [
        ("explain the turn reducer", short_turn()),
        ("run the shell card tests", calls_turn()),
        ("explain it again", short_turn()),
    ] {
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| session_view.begin_turn(prompt, cx));
        });
        play(cx, handle, &session_view, beats);
    }
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("half a mess", cx);
    })
    .unwrap();
    assert_eq!(
        draft(cx, &session_view),
        "half a mess",
        "the composer has the keyboard"
    );
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Trace, cx);
        });
    });
    render(cx, handle);
    (handle, session_view)
}

/// A press on anything of the plane (a control, a block at Far, a card)
/// gives the plane the keyboard, so its keys are the plane's and never land
/// in the composer: `enter` fits the turn chosen and sends nothing, `0` fits
/// and types nothing.
pub(crate) fn a_press_on_the_plane_takes_the_keys_from_the_composer(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let zoom = |cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>| {
        cx.update(|cx| session_view.read(cx).trace_state().zoom())
    };
    let turns = |cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>| {
        cx.update(|cx| session_view.read(cx).conversation.turn_count())
    };
    // The control, then a block at Far, then `enter`.
    let (handle, session_view) = typed_session(&mut cx);
    click(&mut cx, handle, "trace-zoom-out");
    click(&mut cx, handle, "trace-zoom-out");
    assert_eq!(zoom(&mut cx, &session_view), Zoom::Far);
    click(&mut cx, handle, ("trace-frame", 1usize));
    press_key(&mut cx, handle, "enter");
    assert_ne!(
        zoom(&mut cx, &session_view),
        Zoom::Far,
        "enter fitted the turn"
    );
    assert_eq!(draft(&mut cx, &session_view), "half a mess", "nothing sent");
    assert_eq!(turns(&mut cx, &session_view), 3, "no turn begun");

    // A card in a fresh window (no press on the plane yet), then `-` and
    // `0`.
    let (handle2, ws2) = typed_session(&mut cx);
    // A card with no step (a request): a click chooses it and opens its
    // page in the pane, the keyboard left on the plane.
    let card_id = cx.update(|cx| {
        let state = ws2.read(cx).trace_state();
        let (plane, shown) = (state.plane().unwrap(), state.shown().unwrap());
        let (pan, turns) = (state.pan().unwrap(), state.turns());
        shown
            .nodes
            .iter()
            .map(|at| &plane.nodes[*at])
            .find(|placed| {
                placed.rect.y + pan.y > 120. && turns[placed.turn].nodes[placed.node].step.is_none()
            })
            .expect("a card in view")
            .id
    });
    click(&mut cx, handle2, card(card_id));
    press_key(&mut cx, handle2, "-");
    assert_eq!(zoom(&mut cx, &ws2), Zoom::Mid, "the plane heard `-`");
    press_key(&mut cx, handle2, "0");
    assert_eq!(draft(&mut cx, &ws2), "half a mess", "nothing typed");

    // A control alone, then `=`.
    let (handle, session_view) = typed_session(&mut cx);
    click(&mut cx, handle, "trace-zoom-out");
    press_key(&mut cx, handle, "=");
    assert_eq!(
        zoom(&mut cx, &session_view),
        Zoom::Near,
        "the plane heard `=`"
    );
    assert_eq!(draft(&mut cx, &session_view), "half a mess");
}
