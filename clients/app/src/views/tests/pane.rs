//! Pins of the review pane: it opens on a tab, keeps a width within its
//! range, comes back as a launch left it, and `esc` closes its innermost
//! layer first: the field `/` put the keyboard in, then the pane. Words
//! held in a field are a layer too: not pinned, as no pin here can type
//! into a field, and the pane has no reader of them.

use gpui::{KeyDownEvent, Keystroke, TestAppContext};

use super::{session_of, Session, Time};
use crate::views::pane::{WIDTH, WIDTH_RANGE};
use crate::views::Tab;

/// Press `key` in the pane, as its keys reach it.
pub(super) fn press(session: &Session, cx: &mut TestAppContext, key: &str) {
    let event = KeyDownEvent {
        keystroke: Keystroke::parse(key).unwrap(),
        is_held: false,
        prefer_character_input: false,
    };
    session.update(cx, |session_view, window, cx| {
        session_view.pane_key(&event, window, cx);
    });
}

fn pane(session: &Session, cx: &mut TestAppContext) -> (bool, Tab) {
    session.read(cx, |session_view, _| {
        (session_view.pane_open(), session_view.pane_tab())
    })
}

#[gpui::test]
fn the_pane_opens_on_a_tab_and_keeps_its_width_in_range(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    assert_eq!(pane(&session, cx), (false, Tab::Steps));
    assert!((session.read(cx, |session_view, _| session_view.pane_width()) - WIDTH).abs() < 0.5);
    session.update(cx, |session_view, window, cx| {
        session_view.open_pane(Tab::Changes, window, cx);
    });
    assert_eq!(pane(&session, cx), (true, Tab::Changes));
    for (asked, kept) in [(600., 600.), (100., WIDTH_RANGE.0), (5_000., WIDTH_RANGE.1)] {
        session.update(cx, |session_view, _, cx| {
            session_view.set_pane_width(asked, cx);
        });
        let width = session.read(cx, |session_view, _| session_view.pane_width());
        assert!((width - kept).abs() < 0.5, "{asked} is kept as {width}");
    }
    // As a launch left it: closed on a tab, or open on one.
    session.update(cx, super::super::SessionView::close_pane);
    session.update(cx, |session_view, _, cx| {
        session_view.restore_pane(false, Tab::Terminal, cx);
    });
    assert_eq!(pane(&session, cx), (false, Tab::Terminal));
    session.update(cx, |session_view, _, cx| {
        session_view.restore_pane(true, Tab::Changes, cx);
    });
    assert_eq!(pane(&session, cx), (true, Tab::Changes));
}

#[gpui::test]
fn esc_closes_the_filter_then_the_pane(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    session.update(cx, |session_view, window, cx| {
        session_view.open_pane(Tab::Changes, window, cx);
    });
    // `/`: the keyboard in the filter; `esc` there leaves it, the pane stays.
    press(&session, cx, "/");
    session.update(cx, super::super::SessionView::close_pane_top);
    assert_eq!(pane(&session, cx), (true, Tab::Changes));
    session.update(cx, super::super::SessionView::close_pane_top);
    assert_eq!(pane(&session, cx), (false, Tab::Changes));
}

#[gpui::test]
fn esc_closes_the_search_then_the_pane(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    session.update(cx, |session_view, window, cx| {
        session_view.open_pane(Tab::Steps, window, cx);
    });
    press(&session, cx, "/");
    session.update(cx, super::super::SessionView::close_pane_top);
    assert_eq!(pane(&session, cx), (true, Tab::Steps));
    session.update(cx, super::super::SessionView::close_pane_top);
    assert_eq!(pane(&session, cx), (false, Tab::Steps));
}
