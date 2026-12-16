//! The Done boards: inline, large, the last turn's work, and an image after a resume.

use super::*;

/// The Done board: the finished turn, its footer saying `2 files changed`.
pub(crate) fn done_board(cx: HeadlessAppContext, out: &Path, dark: bool) {
    done_with(cx, out, dark, false);
}

/// The Done board with its diff inline (`app-done-diff`), the Light board.
pub(crate) fn done_board_inline(cx: HeadlessAppContext, out: &Path, dark: bool) {
    done_with(cx, out, dark, true);
}

fn done_with(mut cx: HeadlessAppContext, out: &Path, dark: bool, diff_inline: bool) {
    let board = if diff_inline {
        "app-done-diff"
    } else {
        "app-done"
    };
    let (handle, session_view) = done_scene(&mut cx, out, dark, diff_inline, board);
    if !diff_inline {
        the_last_turns_work_opens_and_shuts(&mut cx, handle, &session_view);
        the_image_opens_in_the_pane(&mut cx, handle, &session_view, out, dark);
    }
}

/// The finished turn is the last, and its work is folded to its one row like
/// an earlier turn's (§9.4, §15): a click opens its steps in place, a second
/// shuts them, and the reader is back at the end afterwards.
fn the_last_turns_work_opens_and_shuts(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    let rows =
        |cx: &mut HeadlessAppContext| cx.update(|cx| session_view.read(cx).transcript.row_count());
    let count = rows(cx);
    let works = rows_of(cx, handle, "work", count);
    let work = *works
        .last()
        .expect("the finished turn's work row is in view");
    let before = rows(cx);
    click_on(cx, handle, ("work", work));
    assert_eq!(
        rows(cx),
        before + 5,
        "its five rows came in, in place: the thought, the three reads folded, two edits and the run"
    );
    let open = rows(cx);
    assert_eq!(
        rows_of(cx, handle, "step", open).len(),
        3,
        "two edits and the run, the steps the turn ran"
    );
    click_on(cx, handle, ("work", work));
    assert_eq!(rows(cx), before, "a second click shuts them");
    let list = cx.update(|cx| session_view.read(cx).transcript.list().clone());
    cx.update(|cx| list.update(cx, lulu_app::views::ScrollerState::scroll_to_end));
    render_twice(cx, handle);
}

/// The Done board at the largest text size (`app-done-large`): the same scene,
/// with the size in force before the window opens. It checks no pane; the
/// default board does.
pub(crate) fn done_board_large(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    cx.update(|cx| {
        let look = lulu_app::theme::look(cx)
            .clone()
            .with_size(lulu_app::theme::TextSize::MAX);
        lulu_app::theme::apply(look, None, cx);
    });
    done_scene(&mut cx, out, dark, false, "app-done-large");
}

/// The finished turn in its window, drawn and checked, and captured as `board`.
fn done_scene(
    cx: &mut HeadlessAppContext,
    out: &Path,
    dark: bool,
    diff_inline: bool,
    board: &str,
) -> (WindowHandle<Root>, Entity<SessionView>) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut beats = third_turn_to_the_run();
    beats.extend(answer_beats());
    // The board with no diff open is the one whose last message carries a
    // dropped PNG (§9.4).
    let (handle, session_view) = if diff_inline {
        session(cx, beats)
    } else {
        session_with_image(cx, beats)
    };
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_files_changed(2);
            if diff_inline {
                // The last turn's work is folded once it is done: open it to
                // show its first edit's diff.
                session_view.transcript.unfold_turn(2);
                session_view.transcript.show_diff(2, "c4");
            }
            cx.notify();
        });
    });
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    // The thumbnail is decoded off the window's thread: let it finish, then
    // draw what it made.
    cx.settle();
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    let count = cx.update(|cx| session_view.read(cx).transcript.row_count());
    // The turn is the last and it is done: its work is folded to one row, as
    // an earlier turn's is, unless the board opened it for its diff.
    assert_eq!(
        rows_of(cx, handle, "step", count).len(),
        if diff_inline { 3 } else { 0 },
        "folded: no step in view; opened: two edits and the run"
    );
    assert_eq!(
        rows_of(cx, handle, "pictures", count).len(),
        usize::from(!diff_inline),
        "the dropped PNG is a row of thumbnails under the message"
    );
    assert!(!has(cx, handle, "liveline"), "the turn is over");
    assert!(has(cx, handle, "files-changed"), "2 files changed");
    assert_eq!(
        rows_of(cx, handle, "diff", count).len(),
        usize::from(diff_inline)
    );
    capture(cx, handle, out, &crate::golden::named(board, dark));
    // The earlier turns keep their message and answer, so they reach above
    // the window: read their rows over the whole list. The work row of every
    // turn, with what it says and whether it is open.
    let mut works = Vec::new();
    let found = found_anywhere(cx, handle, &session_view, count, |cx| {
        let rows = rows_of(cx, handle, "work", count);
        for at in &rows {
            let open = cx
                .update_window(handle.into(), |_, window, _| {
                    window
                        .try_find(("work", *at))
                        .and_then(|found| found.expanded())
                })
                .unwrap();
            works.push((*at, value_of(cx, handle, ("work", *at)), open));
        }
        rows
    });
    assert_eq!(
        found.len(),
        3,
        "the work row of each of the three turns: the two earlier turns' folded, and the finished last turn's"
    );
    let (_, meta, open) = works
        .iter()
        .max_by_key(|(at, _, _)| *at)
        .expect("the last turn's work row");
    assert!(
        meta.starts_with("6 steps") && meta.ends_with("24.8s"),
        "the last turn's work row says its steps and its time: {meta}"
    );
    assert_eq!(
        *open,
        Some(diff_inline),
        "the last turn's work is shut, but on the board that opened it for its diff"
    );
    assert_eq!(
        rows_anywhere(cx, handle, &session_view, "answer", count).len(),
        3,
        "the answers of the two earlier turns, and this one"
    );
    assert_eq!(
        rows_anywhere(cx, handle, &session_view, "footer", count).len(),
        3,
        "a footer for every turn"
    );
    (handle, session_view)
}

/// The thumbnail on the Done board shows the image decoded and cut to its
/// box, and a click opens it whole in the pane, in place of a step; `esc`
/// closes the pane, as it does on a step, and the pane reopens on the steps.
fn the_image_opens_in_the_pane(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    out: &Path,
    dark: bool,
) {
    let thumbnail = gpui_kit::SharedString::from("image-2-0");
    assert_eq!(
        value_of(cx, handle, thumbnail.clone()),
        "360×224",
        "decoded, with the image's own size"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(thumbnail.clone(), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.settle();
    render_twice(cx, handle);
    cx.update(|cx| {
        let session_view = session_view.read(cx);
        assert!(session_view.pane_open());
        assert!(
            session_view.pane_picture().is_some(),
            "the pane shows the image"
        );
        assert_eq!(session_view.pane_step(), None, "no step is marked open");
    });
    assert_eq!(
        value_of(cx, handle, "pane-picture"),
        "360×224",
        "the pane's copy is decoded too"
    );
    assert_eq!(
        value_of(cx, handle, "pane-head"),
        "PNG · 360×224 · 237 KB",
        "its format, size and weight"
    );
    capture(
        cx,
        handle,
        out,
        &crate::golden::named("app-image-pane", dark),
    );
    press(cx, handle, "escape");
    cx.update(|cx| {
        let session_view = session_view.read(cx);
        assert!(!session_view.pane_open(), "esc closes the pane");
        assert!(session_view.pane_picture().is_none());
    });
    // `⇧⌘O` opens it again, on the steps: the image was looked at once.
    cx.update(lulu_app::keymap::bind);
    press(cx, handle, "cmd-shift-o");
    cx.update(|cx| {
        let session_view = session_view.read(cx);
        assert!(session_view.pane_open(), "the pane opens again");
        assert!(
            session_view.pane_picture().is_none(),
            "on the steps, not the image"
        );
    });
}

/// A saved session whose message carried an image shows its thumbnail after
/// `/resume`, from the image part the transcript holds.
pub(crate) fn an_image_shows_after_resume(mut cx: HeadlessAppContext) {
    let mut session_view = None;
    let handle = open(&mut cx, 1100., repo(), &mut session_view);
    let session_view = session_view.unwrap();
    let saved = [
        agent::model::Message::user_with_images("what is in [Image #1]?", vec![card_png()]),
        agent::model::Message::assistant_text("A dark panel of text rows."),
    ];
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.resume_saved(
                "s-0".to_string(),
                &saved,
                &agent::turn::trace::Recorded::default(),
                cx,
            );
        });
    });
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.settle();
    render_twice(&mut cx, handle);
    // Row 0 is the saved-session notice; the message is row 1.
    assert!(
        has(&mut cx, handle, ("pictures", 1usize)),
        "a row of thumbnails"
    );
    assert_eq!(
        value_of(&mut cx, handle, gpui_kit::SharedString::from("image-0-0")),
        "360×224",
        "the saved image part is decoded"
    );
}
