//! /project and /archive: the dialog of the session's project, and putting the session away.

use super::*;

fn block_on<F: std::future::Future>(work: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(work)
}

/// `/project` is the Edit project dialog (Create project for an implicit
/// one) by every route: the composer, the palette and the menu act; `esc`
/// closes it and saves nothing.
pub(super) fn project(mut cx: HeadlessAppContext) {
    let (handle, session_view) = window(&mut cx, PathBuf::from("/Users/you/lulu"));
    assert!(
        Builtin::Project.scope().in_app(),
        "the app lists it, as the TUI does"
    );
    for route in ROUTES {
        assert!(!has(&mut cx, handle, "project-dialog"));
        ask(&mut cx, handle, &session_view, Builtin::Project, route);
        assert!(
            has(&mut cx, handle, "project-dialog"),
            "{route:?} opens the project dialog"
        );
        press(&mut cx, handle, "escape");
        assert!(!has(&mut cx, handle, "project-dialog"), "esc closes it");
    }
    // Typed with words after it, the app does not do them: it says so, and
    // opens the dialog that does.
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_composer_text("/project add /Users/you/guards", window, cx);
        });
    })
    .unwrap();
    press(&mut cx, handle, "enter");
    assert!(has(&mut cx, handle, "project-dialog"));
    assert_eq!(
        saying(&mut cx, &session_view).as_deref(),
        Some("In the app, /project opens the project dialog; add and remove folders there.")
    );
    press(&mut cx, handle, "escape");
}

/// `/archive` puts the session away and starts a new one, as the terminal's
/// does, from the composer, the palette and the menu: the saved session is
/// kept and marked, the view is cleared as `/clear` clears it, and the tray says
/// what the SDK says. A turn that runs refuses it, and with nothing saved yet
/// it says to send a message first.
pub(super) fn archive(mut cx: HeadlessAppContext) {
    let (link, log, _dir) = stand_in(true, Ok(None));
    let memory = Arc::clone(&link.memory);
    let (handle, session_view) = window_with(&mut cx, PathBuf::from("/Users/you/lulu"), Some(link));
    for (n, route) in ROUTES.into_iter().enumerate() {
        let id = format!("s-{n}");
        block_on(memory.save_transcript(
            &id,
            &[agent::Message::user("fix the bridge")],
            "m",
            "/Users/you/lulu",
        ))
        .unwrap();
        answered(&mut cx, &session_view, &[text("An answer.")]);
        cx.update(|cx| {
            session_view.update(cx, |session_view, _| {
                session_view.current = Some(id.clone());
            });
        });
        ask(&mut cx, handle, &session_view, Builtin::Archive, route);
        settle(&mut cx);
        assert!(
            block_on(memory.session_meta(&id)).unwrap().archived,
            "{route:?}: kept, and put away"
        );
        assert_eq!(
            turns(&mut cx, &session_view),
            0,
            "{route:?}: the view is cleared"
        );
        cx.update(|cx| assert_eq!(session_view.read(cx).current, None, "{route:?}"));
        assert_eq!(
            saying(&mut cx, &session_view).as_deref(),
            Some("Archived fix the bridge"),
            "{route:?}"
        );
        // The agent answers the reset, as it does, which ends the wait.
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| {
                session_view.apply_events(vec![AgentEvent::SessionCleared], cx);
            });
        });
    }
    assert_eq!(seen(&log), vec![Seen::NewSession; 3]);

    // While a turn runs it is refused and nothing is cleared.
    block_on(memory.save_transcript(
        "s-busy",
        &[agent::Message::user("busy")],
        "m",
        "/Users/you/lulu",
    ))
    .unwrap();
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.current = Some("s-busy".to_string());
            session_view.begin_turn("first", cx);
        });
    });
    ask(
        &mut cx,
        handle,
        &session_view,
        Builtin::Archive,
        Route::Palette,
    );
    settle(&mut cx);
    assert!(!block_on(memory.session_meta("s-busy")).unwrap().archived);
    assert_eq!(turns(&mut cx, &session_view), 1, "nothing is cleared");
    cx.update(|cx| {
        assert_eq!(
            session_view.read(cx).notices.last().map(String::as_str),
            Some(agent::present::session_in_use("s-busy").as_str())
        );
    });

    // Nothing saved yet: no id to put away.
    let (link, _log, _dir) = stand_in(true, Ok(None));
    let (handle, session_view) = window_with(&mut cx, PathBuf::from("/Users/you/lulu"), Some(link));
    ask(
        &mut cx,
        handle,
        &session_view,
        Builtin::Archive,
        Route::Composer,
    );
    settle(&mut cx);
    cx.update(|cx| {
        assert_eq!(
            session_view.read(cx).notices.last().map(String::as_str),
            Some(agent::present::ARCHIVE_NOTHING_SAVED)
        );
    });
}
