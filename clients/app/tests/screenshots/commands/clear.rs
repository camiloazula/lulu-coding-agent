//! /clear: alone, behind a turn, and with the agent stopped.

use super::*;

/// `/clear` starts a new conversation: the turns, the queue and the cards go,
/// the next message is a new session's. A turn that runs makes it ask first,
/// and `esc` keeps the conversation.
pub(super) fn clear(mut cx: HeadlessAppContext) {
    let (handle, session_view) = window(&mut cx, PathBuf::from("/Users/you/lulu-coding-agent"));
    for route in ROUTES {
        answered(&mut cx, &session_view, &[text("An answer.")]);
        cx.update(|cx| {
            session_view.update(cx, |session_view, _| {
                session_view.current = Some("s-1".to_string());
                session_view.notices.push("an old notice".to_string());
            });
        });
        assert_eq!(turns(&mut cx, &session_view), 1);
        ask(&mut cx, handle, &session_view, Builtin::Clear, route);
        assert_eq!(
            turns(&mut cx, &session_view),
            0,
            "{route:?}: the conversation is gone"
        );
        cx.update(|cx| {
            let session_view = session_view.read(cx);
            assert_eq!(
                session_view.current, None,
                "{route:?}: the next message reserves an id"
            );
            assert!(session_view.notices.is_empty());
            assert_eq!(
                session_view.open_popover_kind(),
                None,
                "{route:?}: a turn that ended asks nothing"
            );
        });
        // With no agent to reset, the view is cleared all the same and says so.
        assert_eq!(
            saying(&mut cx, &session_view).as_deref(),
            Some(agent::present::CLEARED_AGENT_GONE)
        );
    }

    // While a turn runs, with a message queued behind it and a side question
    // open, it asks first.
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| session_view.begin_turn("first", cx));
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.input("second", cx);
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(
        has(&mut cx, handle, ("queued", 0usize)),
        "queued behind the turn"
    );
    for route in ROUTES {
        ask(&mut cx, handle, &session_view, Builtin::Clear, route);
        cx.update(|cx| {
            assert_eq!(
                session_view.read(cx).open_popover_kind(),
                Some(TrayFact::Clear),
                "{route:?}"
            );
        });
        assert_eq!(
            turns(&mut cx, &session_view),
            1,
            "nothing is cleared before the answer"
        );
        // The safe row has the focus: enter keeps the conversation.
        press(&mut cx, handle, "enter");
        cx.update(|cx| assert_eq!(session_view.read(cx).open_popover_kind(), None));
        assert_eq!(turns(&mut cx, &session_view), 1, "{route:?}: kept");
        assert!(has(&mut cx, handle, ("queued", 0usize)));
    }
    ask(
        &mut cx,
        handle,
        &session_view,
        Builtin::Clear,
        Route::Composer,
    );
    press(&mut cx, handle, "escape");
    assert_eq!(
        turns(&mut cx, &session_view),
        1,
        "esc keeps the conversation"
    );
    ask(
        &mut cx,
        handle,
        &session_view,
        Builtin::Clear,
        Route::Composer,
    );
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("popover-row-clear", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(turns(&mut cx, &session_view), 0, "cleared once confirmed");
    assert!(
        !has(&mut cx, handle, ("queued", 0usize)),
        "the queue is dropped"
    );
    cx.update(|cx| assert!(!session_view.read(cx).conversation.running()));
}

/// `/clear` while a turn runs, with a message queued behind it: the queue and
/// the id go at once, what the old turn still sends is dropped, and a message
/// written meanwhile waits for the agent's `SessionCleared` and then goes
/// under a new session, never the old one.
pub(super) fn clear_behind_a_turn(mut cx: HeadlessAppContext) {
    let (link, log, _dir) = stand_in(true, Ok(None));
    let (handle, session_view) = window_with(&mut cx, PathBuf::from("/Users/you/lulu"), Some(link));
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.current = Some("s-old".to_string());
            session_view.begin_turn("first", cx);
        });
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.input("second", cx);
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(has(&mut cx, handle, ("queued", 0usize)));

    ask(
        &mut cx,
        handle,
        &session_view,
        Builtin::Clear,
        Route::Composer,
    );
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("popover-row-clear", cx);
        window.render_frame(cx);
    })
    .unwrap();
    settle(&mut cx);
    assert_eq!(
        seen(&log),
        [Seen::NewSession],
        "the agent was asked to reset"
    );
    assert!(
        !has(&mut cx, handle, ("queued", 0usize)),
        "the queue went at once"
    );
    assert_eq!(turns(&mut cx, &session_view), 0);
    cx.update(|cx| assert_eq!(session_view.read(cx).current, None, "and the id"));
    assert_eq!(
        saying(&mut cx, &session_view).as_deref(),
        Some(agent::present::CONVERSATION_CLEARED)
    );

    // Written while the agent still ends the old turn: it waits.
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("third", cx);
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(
        has(&mut cx, handle, ("queued", 0usize)),
        "queued behind the clear"
    );

    // The cancelled turn ends in a batch of its own, as the pump can deliver
    // it, with what it still said and saved.
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.apply_events(vec![text("late words")], cx);
            session_view.apply_events(
                vec![
                    AgentEvent::SessionSaved {
                        session_id: "s-old".to_string(),
                    },
                    AgentEvent::TurnIdle,
                ],
                cx,
            );
        });
    });
    settle(&mut cx);
    assert_eq!(
        seen(&log),
        [Seen::NewSession],
        "nothing went to the old session"
    );
    assert_eq!(
        turns(&mut cx, &session_view),
        0,
        "the old turn does not come back"
    );
    cx.update(|cx| assert_eq!(session_view.read(cx).current, None));
    assert!(has(&mut cx, handle, ("queued", 0usize)));

    // The agent answers: the queue goes, under a new session.
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.apply_events(vec![AgentEvent::SessionCleared], cx);
        });
    });
    settle(&mut cx);
    assert_eq!(
        seen(&log),
        [
            Seen::NewSession,
            Seen::Chat {
                session: "s-new".to_string(),
                text: "third".to_string()
            }
        ]
    );
    cx.update(|cx| assert_eq!(session_view.read(cx).current.as_deref(), Some("s-new")));
}

/// `/clear` with the agent stopped clears the view and says so, not that it
/// cleared the conversation.
pub(super) fn clear_with_the_agent_stopped(mut cx: HeadlessAppContext) {
    let (link, log, _dir) = stand_in(false, Ok(None));
    let (handle, session_view) = window_with(&mut cx, PathBuf::from("/Users/you/lulu"), Some(link));
    answered(&mut cx, &session_view, &[text("An answer.")]);
    cx.update(|cx| {
        session_view.update(cx, |session_view, _| {
            session_view.current = Some("s-old".to_string());
        });
    });
    ask(
        &mut cx,
        handle,
        &session_view,
        Builtin::Clear,
        Route::Palette,
    );
    assert_eq!(
        turns(&mut cx, &session_view),
        0,
        "the view is cleared all the same"
    );
    cx.update(|cx| assert_eq!(session_view.read(cx).current, None));
    assert_eq!(
        saying(&mut cx, &session_view).as_deref(),
        Some(agent::present::CLEARED_AGENT_GONE)
    );
    assert!(seen(&log).is_empty());
}
