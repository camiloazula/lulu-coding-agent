//! Pins of the open sessions: which is in front as they are adopted and
//! closed, the ask before a close, Back and Forward, and `ctrl-tab`.

use gpui::TestAppContext;

use super::window_of;
use crate::history::Way;

/// Three sessions in one workspace, none saved.
const THREE: [(usize, Option<&str>); 3] = [(0, None), (0, None), (0, None)];

#[gpui::test]
fn adopting_three_sessions_puts_the_last_in_front(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&[]], &THREE);
    assert_eq!(opened.read(cx, |shell, _| shell.sessions().count()), 3);
    assert_eq!(
        opened.read(cx, |shell, _| shell.sessions().front_index()),
        2
    );
    assert_eq!(opened.front(cx), Some(2));
    assert_eq!(
        opened.read(cx, |shell, _| shell.recent_open_sessions()),
        [2, 1, 0],
        "the one last in front first"
    );
    assert!(opened.read(cx, |shell, _| shell.history().can_go(Way::Back)));
    assert!(!opened.read(cx, |shell, _| shell.history().can_go(Way::Forward)));
}

#[gpui::test]
fn closing_the_front_session_goes_to_the_one_the_history_stands_on(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&[]], &THREE);
    // The history is the first, second, third and first again: the nearest
    // session of the workspace would be the second, the history says the
    // third.
    opened.update(cx, |shell, window, cx| shell.switch_to(0, window, cx));
    assert_eq!(opened.front(cx), Some(0));
    opened.update(cx, |shell, window, cx| shell.close_session(0, window, cx));
    assert_eq!(opened.open(cx), [1, 2]);
    assert_eq!(opened.front(cx), Some(2));
    assert!(!opened.read(cx, |shell, _| shell.closing().is_up()));
    // With nothing left to stand on, the nearest session before it.
    opened.update(cx, |shell, window, cx| shell.close_session(1, window, cx));
    assert_eq!(opened.open(cx), [1]);
    assert_eq!(opened.front(cx), Some(1));
}

#[gpui::test]
fn a_close_with_a_turn_running_asks_and_a_quiet_one_does_not(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&[]], &[(0, None), (0, None)]);
    cx.update(|cx| {
        opened.sessions[0].update(cx, |session_view, cx| {
            session_view.begin_turn("Fix the flaky test", cx);
        });
    });
    opened.update(cx, |shell, window, cx| shell.close_session(0, window, cx));
    assert_eq!(
        opened.read(cx, |shell, _| shell
            .closing()
            .asked()
            .map(|(title, body)| (title.to_string(), body.to_string()))),
        Some((
            "Close “Fix the flaky test”?".to_string(),
            "A turn is running; closing stops it.".to_string()
        ))
    );
    assert_eq!(opened.open(cx), [0, 1], "nothing closed yet");
    // Keep open leaves both; the quiet one closes at once.
    opened.update(cx, |shell, window, cx| {
        shell.answer_close(false, window, cx);
    });
    assert!(!opened.read(cx, |shell, _| shell.closing().is_up()));
    opened.update(cx, |shell, window, cx| shell.close_session(1, window, cx));
    assert!(!opened.read(cx, |shell, _| shell.closing().is_up()));
    assert_eq!(opened.open(cx), [0]);
    // Asked again, Close session closes it.
    opened.update(cx, |shell, window, cx| shell.close_session(0, window, cx));
    assert!(opened.read(cx, |shell, _| shell.closing().is_up()));
    opened.update(cx, |shell, window, cx| shell.answer_close(true, window, cx));
    assert_eq!(opened.open(cx), Vec::<usize>::new());
}

#[gpui::test]
fn back_and_forward_walk_the_sessions_that_were_in_front(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&[]], &THREE);
    let go = |way: Way, cx: &mut TestAppContext| {
        opened.update(cx, |shell, window, cx| shell.walk_history(way, window, cx));
        opened.front(cx)
    };
    assert_eq!(go(Way::Back, cx), Some(1));
    assert_eq!(go(Way::Back, cx), Some(0));
    assert!(!opened.read(cx, |shell, _| shell.history().can_go(Way::Back)));
    assert_eq!(go(Way::Back, cx), Some(0), "nowhere to go does nothing");
    assert_eq!(go(Way::Forward, cx), Some(1));
    // A session brought to the front drops what was ahead.
    opened.update(cx, |shell, window, cx| shell.switch_to(0, window, cx));
    assert!(!opened.read(cx, |shell, _| shell.history().can_go(Way::Forward)));
    assert_eq!(go(Way::Back, cx), Some(1));
    assert_eq!(go(Way::Forward, cx), Some(0));
}

#[gpui::test]
fn ctrl_tab_cycles_recent_first_and_lands_on_release(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&[]], &THREE);
    opened.update(cx, |shell, window, cx| shell.cycle_recent(1, window, cx));
    assert_eq!(opened.front(cx), Some(1));
    assert!(opened.read(cx, |shell, _| shell.history().is_cycling()));
    opened.update(cx, |shell, window, cx| shell.cycle_recent(1, window, cx));
    assert_eq!(opened.front(cx), Some(0));
    assert_eq!(
        opened.read(cx, |shell, _| shell.recent_open_sessions()),
        [2, 1, 0],
        "passing through a session reorders nothing"
    );
    opened.update(cx, |shell, window, cx| shell.cycle_recent(1, window, cx));
    assert_eq!(opened.front(cx), Some(2), "round to the start");
    opened.update(cx, |shell, window, cx| shell.cycle_recent(-1, window, cx));
    assert_eq!(opened.front(cx), Some(0));
    // Letting `ctrl` go lands there: first in the list, and in the history.
    opened.update(cx, |shell, _, cx| shell.end_cycle(cx));
    assert!(!opened.read(cx, |shell, _| shell.history().is_cycling()));
    assert_eq!(
        opened.read(cx, |shell, _| shell.recent_open_sessions()),
        [0, 2, 1]
    );
    opened.update(cx, |shell, window, cx| {
        shell.walk_history(Way::Back, window, cx);
    });
    assert_eq!(opened.front(cx), Some(2));
    // A first `ctrl-shift-tab` reaches the session least recently in front.
    opened.update(cx, |shell, window, cx| shell.cycle_recent(-1, window, cx));
    assert_eq!(opened.front(cx), Some(1));
}
