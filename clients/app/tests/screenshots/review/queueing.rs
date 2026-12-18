//! A revert asked while a model turn runs, held for the turn's end.

use std::path::Path;

use agent::turn::{Block, ToolStatus};
use capability_permission::Mode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, Entity, HeadlessAppContext};
use lulu_app::views::SessionView;

use super::support::{click, menu_of, settle, wait};
use super::{reverts, LiveWindow};
use crate::Settle as _;

/// A revert asked while a model turn runs is held: its button says `Revert
/// queued`, nothing is touched, and when the turn has ended the revert runs
/// and lands after the turn's footer as a step of its own, settled `Done`
/// (a step added during the turn would have been settled as failed by it).
pub(crate) fn then_queue_a_revert_during_a_turn(live: &mut LiveWindow<'_>) {
    let cx = &mut *live.cx;
    let handle = live.handle;
    let session_view = &live.session_view;
    let workspace = live.workspace.as_path();
    // The commit left `d.txt` changed: the session wrote `y`, it first saw `x`.
    assert_eq!(
        std::fs::read_to_string(workspace.join("d.txt")).unwrap(),
        "y\n"
    );
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_mode(Mode::Bypass, cx);
        });
    });
    settle(cx, handle);
    let (before, _) = reverts(cx, session_view);
    let turns = cx.update(|cx| session_view.read(cx).conversation.turns().len());

    a_slow_turn_starts(cx, handle, session_view);
    a_revert_asked_mid_turn(cx, handle, session_view);
    quit_under_help(cx, handle, session_view);
    a_message_behind_the_revert(cx, handle, session_view, workspace, before);
    the_revert_runs_after_the_turn(cx, handle, session_view, workspace, [before, turns]);
}

/// The label of the control `id`, if it is drawn.
fn label_of(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    id: &'static str,
) -> Option<String> {
    cx.update_window(handle, |_, window, _| {
        window
            .try_find(id)
            .and_then(|found| found.label().map(ToString::to_string))
    })
    .unwrap()
}

/// A turn that takes its time: the fake model waits before it answers.
fn a_slow_turn_starts(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    session_view: &Entity<SessionView>,
) {
    // A turn that takes its time (the fake model waits before it answers).
    cx.update_window(handle, |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_composer_text("a slow answer please", window, cx);
        });
        window.render_frame(cx);
        window.click("send", cx);
        window.render_frame(cx);
    })
    .unwrap();
    wait(cx, handle, "the slow turn to start", session_view, {
        let session_view = session_view.clone();
        move |cx| cx.update(|cx| session_view.read(cx).conversation.running())
    });
}

/// Asked mid-turn the revert is queued; closing the session says it goes
/// with it, and keeps it when the close is turned down.
fn a_revert_asked_mid_turn(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    session_view: &Entity<SessionView>,
) {
    // Asked mid-turn: the question is the same, the answer queues it.
    menu_of(cx, handle, session_view, "d.txt");
    click(cx, handle, "revert-file");
    click(cx, handle, "revert-confirm");
    assert_eq!(
        cx.update(|cx| session_view.read(cx).queued_run()),
        Some("Revert d.txt".to_string()),
        "held for the end of the turn"
    );
    // Closing the session now asks, and says the held revert goes with it
    // (it is not run: nothing was touched on disk).
    let shell = cx
        .update(|cx| session_view.read(cx).shell())
        .expect("in a window");
    cx.update_window(handle, |_, window, cx| {
        shell.update(cx, |shell, cx| shell.close_front_session(window, cx));
    })
    .unwrap();
    cx.update(|cx| {
        let (_, body) = shell.read(cx).closing().asked().expect("it asks");
        assert!(
            body.ends_with("It also drops the queued Revert d.txt."),
            "{body}"
        );
    });
    cx.update_window(handle, |_, window, cx| {
        shell.update(cx, |shell, cx| shell.answer_close(false, window, cx));
    })
    .unwrap();
    assert_eq!(
        cx.update(|cx| session_view.read(cx).queued_run()),
        Some("Revert d.txt".to_string()),
        "kept: it is still held"
    );
}

/// `⌘Q` under the Help sheet goes through the quit guard, the revert held.
fn quit_under_help(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    session_view: &Entity<SessionView>,
) {
    // `⌘Q` under the window's Help sheet goes through the session's quit
    // guard: it says the revert would be dropped, and the sheet is gone so
    // that the notice is seen. One tick each, not `settle`: the slow turn
    // answers 1.5 s after it was sent, and the revert must still be held
    // when `⌘Q` asks (Help opens on the next tick, `⌘Q` is handled at once).
    let tick = |cx: &mut HeadlessAppContext| {
        cx.settle();
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
    };
    cx.update(lulu_app::keymap::bind);
    cx.update(|cx| lulu_app::views::help::open(lulu_app::help_sections::HelpSection::Keys, cx));
    tick(cx);
    cx.update(|cx| assert!(lulu_app::views::help::current(cx).is_some(), "Help is up"));
    cx.update_window(handle, |_, window, cx| window.press("cmd-q", cx))
        .unwrap();
    tick(cx);
    cx.update(|cx| {
        assert!(
            lulu_app::views::help::current(cx).is_none(),
            "the sheet went"
        );
        assert!(
            session_view
                .read(cx)
                .notices
                .iter()
                .any(|notice| notice.contains("quitting drops it: quit again to quit")),
            "the guard spoke: {:?}",
            session_view.read(cx).notices
        );
        assert_eq!(
            session_view.read(cx).queued_run(),
            Some("Revert d.txt".to_string())
        );
    });
}

/// A message written after the revert queues behind it; nothing is touched
/// while the turn runs.
fn a_message_behind_the_revert(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    session_view: &Entity<SessionView>,
    workspace: &Path,
    before: usize,
) {
    // A message written after the revert was confirmed goes behind it: its
    // turn never runs on the file the person asked to have put back.
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.queue_message("and then say hello".to_string(), cx);
        });
    });
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
    assert_eq!(
        label_of(cx, handle, "revert-all").as_deref(),
        Some("Revert queued"),
        "the toolbar says so"
    );
    assert_eq!(
        label_of(cx, handle, "commit").as_deref(),
        Some("Commit 2 files…")
    );
    assert_eq!(
        std::fs::read_to_string(workspace.join("d.txt")).unwrap(),
        "y\n",
        "nothing is touched while the turn runs"
    );
    assert_eq!(
        reverts(cx, session_view).0,
        before,
        "no step joins the turn that is running"
    );
}

/// The turn ends, then the revert runs and lands after the turn's footer;
/// `counts` are the reverts and the turns there were before.
fn the_revert_runs_after_the_turn(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    session_view: &Entity<SessionView>,
    workspace: &Path,
    counts: [usize; 2],
) {
    let [before, turns] = counts;
    // The turn ends; then the revert runs.
    wait(
        cx,
        handle,
        "the queued revert and the message behind it",
        session_view,
        {
            let session_view = session_view.clone();
            move |cx| {
                reverts(cx, &session_view).0 == before + 1
                    && cx.update(|cx| session_view.read(cx).queued_run().is_none())
                    && cx.update(|cx| session_view.read(cx).conversation.turns().len() == turns + 2)
                    && !cx.update(|cx| session_view.read(cx).conversation.running())
            }
        },
    );
    wait(cx, handle, "the revert to settle", session_view, {
        let session_view = session_view.clone();
        move |cx| reverts(cx, &session_view).1 == Some(ToolStatus::Done)
    });
    assert_eq!(
        std::fs::read_to_string(workspace.join("d.txt")).unwrap(),
        "x\n",
        "the file is back to what the session first saw"
    );
    cx.update(|cx| {
        let state = session_view.read(cx);
        let turns_now = state.conversation.turns();
        assert_eq!(
            turns_now.len(),
            turns + 2,
            "the message, then the one written after the revert"
        );
        assert_eq!(
            turns_now.last().and_then(|turn| turn.message),
            Some("and then say hello"),
            "it ran after the revert"
        );
        let blocks = &turns_now[turns].blocks;
        let footer = blocks
            .iter()
            .position(|block| matches!(block, Block::Stats { .. }))
            .expect("the turn's footer");
        let revert = blocks
            .iter()
            .position(|block| matches!(block, Block::ToolCall { name, .. } if name == "revert"))
            .expect("the revert's step");
        assert!(revert > footer, "the step lands after the turn's own end");
    });
    assert_eq!(
        label_of(cx, handle, "revert-all").as_deref(),
        Some("Revert all…")
    );
}
