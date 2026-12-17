//! Pins of the composer's popovers, of what `esc` closes first, and of the
//! queue's own hands: which popover each tray fact opens, what it lists and
//! where the keyboard is, what `↓` and `⏎` change in the facts, and the
//! order `esc` walks. The queue's order behind a turn is `outbox.rs`'s.

use gpui::{AppContext as _, TestAppContext};

use super::{session_of, Session, Time};
use crate::views::composer::TrayFact;

/// The open popover: which, its rows' ids, and the row with the focus.
fn popover(session: &Session, cx: &mut TestAppContext) -> Option<(TrayFact, Vec<String>, String)> {
    session.read(cx, |session_view, _| {
        let open = session_view.composer.open.as_ref()?;
        let rows = open.sheet.rows().iter().map(|row| row.id.clone()).collect();
        Some((
            session_view.open_popover_kind()?,
            rows,
            session_view.open_popover_focus().unwrap_or_default(),
        ))
    })
}

/// Press each of `keys` on the session's window, one after the other.
fn press(session: &Session, cx: &mut TestAppContext, keys: &[&str]) {
    for keys in keys {
        cx.update_window(session.window.into(), |_, window, cx| {
            gpui_kit::test::TestWindowExt::press(window, keys, cx);
        })
        .unwrap();
        super::super::test_support::settle(cx);
    }
}

fn open(session: &Session, cx: &mut TestAppContext, which: TrayFact) {
    session.update(cx, |session_view, window, cx| {
        session_view.open_popover(which, window, cx);
    });
}

#[gpui::test]
fn the_mode_popover_lists_the_modes_and_a_choice_sets_one(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    let before = session.read(cx, |session_view, _| session_view.facts.mode());
    open(&session, cx, TrayFact::Mode);
    let (which, rows, focus) = popover(&session, cx).unwrap();
    assert_eq!(which, TrayFact::Mode);
    assert_eq!(focus, before.as_str(), "the keyboard on the mode in use");
    let at = rows.iter().position(|id| *id == focus).unwrap();
    let next = rows[at + 1].clone();
    press(&session, cx, &["down"]);
    assert_eq!(popover(&session, cx).unwrap().2, next);
    press(&session, cx, &["enter"]);
    assert!(popover(&session, cx).is_none(), "a choice closes it");
    assert_eq!(
        session.read(cx, |session_view, _| session_view
            .facts
            .mode()
            .as_str()
            .to_string()),
        next
    );
}

#[gpui::test]
fn the_profile_popover_sets_the_profile(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    let before = session.read(cx, |session_view, _| session_view.facts.profile());
    open(&session, cx, TrayFact::Profile);
    let (which, rows, focus) = popover(&session, cx).unwrap();
    assert_eq!(which, TrayFact::Profile);
    assert_eq!(rows, ["agents", "claude", "off"]);
    assert_eq!(focus, before.as_str());
    // `↑` stops at the first row; `↓ ⏎` chooses the next.
    press(&session, cx, &["up"]);
    assert_eq!(popover(&session, cx).unwrap().2, "agents");
    press(&session, cx, &["down", "enter"]);
    assert!(popover(&session, cx).is_none());
    assert_eq!(
        session.read(cx, |session_view, _| session_view
            .facts
            .profile()
            .as_str()
            .to_string()),
        "claude"
    );
}

#[gpui::test]
fn the_add_and_clear_popovers_list_their_rows_and_esc_closes(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    open(&session, cx, TrayFact::Add);
    let (which, rows, focus) = popover(&session, cx).unwrap();
    assert_eq!(which, TrayFact::Add);
    assert_eq!(
        rows,
        [
            crate::tray_popovers::ADD_FILES,
            crate::tray_popovers::ADD_FOLDER,
            crate::tray_popovers::ADD_COMMANDS,
            crate::tray_popovers::ADD_SKILLS,
            crate::tray_popovers::ADD_PLUGINS
        ]
    );
    assert_eq!(focus, crate::tray_popovers::ADD_FILES);
    press(&session, cx, &["escape"]);
    assert!(popover(&session, cx).is_none());
    // Another popover takes the place of the one open.
    open(&session, cx, TrayFact::Clear);
    open(&session, cx, TrayFact::Status);
    assert_eq!(popover(&session, cx).unwrap().0, TrayFact::Status);
    open(&session, cx, TrayFact::Clear);
    let (_, rows, _) = popover(&session, cx).unwrap();
    assert_eq!(
        rows,
        [crate::tray_popovers::KEEP, crate::tray_popovers::CLEAR]
    );
    // Keep closes it and changes nothing.
    press(&session, cx, &["enter"]);
    assert!(popover(&session, cx).is_none());
}

/// What is up over the composer: the popover's kind, the meter's card, the
/// @ list, the slash list, and the text.
fn layers(
    session: &Session,
    cx: &mut TestAppContext,
) -> (Option<TrayFact>, bool, bool, bool, String) {
    session.read(cx, |session_view, cx| {
        (
            session_view.open_popover_kind(),
            session_view.meter_card_open(),
            session_view.files_open(),
            session_view.slash_open(),
            session_view.composer.text(cx),
        )
    })
}

fn escape(session: &Session, cx: &mut TestAppContext) -> bool {
    session.update(cx, |session_view, window, cx| {
        session_view.escape(window, cx)
    })
}

#[gpui::test]
fn esc_closes_the_layer_on_top_then_clears_on_a_second_press(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    // Nothing up and no text: `esc` does nothing.
    assert!(!escape(&session, cx));
    // The meter's card is closed first, and opening it closes a popover.
    open(&session, cx, TrayFact::Mode);
    session.update(cx, |session_view, window, cx| {
        session_view.open_meter_card(window, cx);
    });
    assert_eq!(
        layers(&session, cx),
        (None, true, false, false, String::new())
    );
    assert!(escape(&session, cx));
    assert_eq!(
        layers(&session, cx),
        (None, false, false, false, String::new())
    );
    // A popover: closed, the text kept.
    session.update(cx, |session_view, window, cx| {
        session_view.set_text("draft", window, cx);
        session_view.open_popover(TrayFact::Effort, window, cx);
    });
    assert!(escape(&session, cx));
    assert_eq!(
        layers(&session, cx),
        (None, false, false, false, "draft".to_string())
    );
    // Then the text: the first press arms, the second clears.
    assert!(escape(&session, cx));
    assert_eq!(layers(&session, cx).4, "draft");
    assert!(escape(&session, cx));
    assert_eq!(layers(&session, cx).4, "");
    // A popover opened between two presses disarms the first.
    session.update(cx, |session_view, window, cx| {
        session_view.set_text("again", window, cx);
    });
    assert!(escape(&session, cx));
    open(&session, cx, TrayFact::Mode);
    assert!(escape(&session, cx));
    assert!(escape(&session, cx));
    assert_eq!(layers(&session, cx).4, "again", "armed anew, not cleared");
}

#[gpui::test]
fn the_queue_takes_removes_and_clears(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    let queued = |cx: &mut TestAppContext| {
        session.read(cx, |session_view, _| session_view.queued_messages())
    };
    for text in ["one", "two", "three"] {
        session.update(cx, |session_view, _, cx| {
            session_view.queue_message(text.to_string(), cx);
        });
    }
    assert_eq!(queued(cx), ["one", "two", "three"]);
    session.update(cx, |session_view, _, cx| session_view.remove_queued(1, cx));
    assert_eq!(queued(cx), ["one", "three"]);
    // Out of range removes nothing.
    session.update(cx, |session_view, _, cx| session_view.remove_queued(5, cx));
    assert_eq!(queued(cx), ["one", "three"]);
    session.update(cx, |session_view, _, _| session_view.clear_queue());
    assert!(queued(cx).is_empty());
}
