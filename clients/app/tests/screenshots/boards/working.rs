//! The Working board and its clicks, and the 2,000-step session the list scrolls.

use super::*;

/// The Working board: two turns with their work folded, the third open with its thought, its
/// three reads folded, two edits and a `Run` still going, the live line
/// and a queued message.
pub(crate) fn working(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut beats = third_turn_to_the_run();
    beats.push(Beat::Events(vec![
        run("c6", "cargo test -p lulu shell_card"),
        AgentEvent::UsageUpdate {
            input_tokens: 6_100,
            output_tokens: 3_100,
        },
    ]));
    beats.push(wait(14_000));
    // A draw after the wait, which no event came with.
    let (handle, session_view) = session(&mut cx, beats);
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.queue_message("then update @docs/design/tui.md §9.18".to_string(), cx);
        });
    });
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();

    let count = cx.update(|cx| session_view.read(cx).transcript.row_count());
    let works = rows_of(&mut cx, handle, "work", count);
    assert_eq!(works.len(), 2, "two turns with folded work: {works:?}");
    assert_eq!(
        value_of(&mut cx, handle, ("work", works[0])),
        "3 steps · 8.1s",
        "a folded work says its steps and its time"
    );
    assert_eq!(
        value_of(&mut cx, handle, ("work", works[1])),
        "2 steps · 5.4s"
    );
    assert_eq!(
        rows_of(&mut cx, handle, "answer", count).len(),
        2,
        "the earlier turns keep their answers in full"
    );
    let steps = rows_of(&mut cx, handle, "step", count);
    assert_eq!(steps.len(), 3, "two edits and the run: {steps:?}");
    assert_eq!(
        value_of(&mut cx, handle, ("step", steps[2])),
        "running 14s · output in the pane"
    );
    assert_eq!(
        value_of(&mut cx, handle, ("step", steps[0])),
        "+1 −1 · 12ms"
    );
    assert_eq!(
        rows_of(&mut cx, handle, "fold", count).len(),
        1,
        "three reads fold"
    );
    assert_eq!(rows_of(&mut cx, handle, "thought", count).len(), 1);
    assert!(has(&mut cx, handle, "liveline"), "the live line");
    // The line's critter, in the place of the ring: a scene's box 53.4 by
    // 40.9 px round a mark 44 px wide, whose middle is the middle of the
    // line's height; the steps keep their ring.
    let (line, mark) = cx
        .update_window(handle.into(), |_, window, _| {
            (
                window.find("liveline").bounds(),
                window.find("live-mark").bounds(),
            )
        })
        .unwrap();
    let (width, height) = lulu_app::scene::stage_px();
    assert!((mark.size.width.as_f32() - width).abs() < 0.5, "{mark:?}");
    assert!((mark.size.height.as_f32() - height).abs() < 0.5, "{mark:?}");
    assert!(
        (mark.size.width.as_f32() * 560. / lulu_app::scene::STAGE[2] - 44.).abs() < 0.5,
        "the critter is 44 px wide: {mark:?}"
    );
    assert!(
        (mark.origin.y.as_f32() + lulu_app::scene::middle() - line.center().y.as_f32()).abs() < 0.5,
        "centred on the line: {mark:?} in {line:?}"
    );
    assert!(
        !has(&mut cx, handle, "stop"),
        "no Stop on the line: the composer's send button is the one"
    );
    assert!(has(&mut cx, handle, "send"), "the composer's Stop");
    assert!(
        has(&mut cx, handle, ("queued", 0usize)),
        "the queued message"
    );
    assert!(has(&mut cx, handle, ("edit-queued", 0usize)));
    assert!(has(&mut cx, handle, ("remove-queued", 0usize)));
    assert_eq!(
        rows_of(&mut cx, handle, "footer", count).len(),
        2,
        "the earlier turns' footers, none for the one that runs"
    );
    // Each icon is painted in its role: done `ok`, the running ring `accent`,
    // the thought's sparkles and the queued row's arrow `hint` (§5), in either
    // theme.
    let thoughts = rows_of(&mut cx, handle, "thought", count);
    crate::theme::drawn_in_roles(
        &mut cx,
        handle,
        &[
            (("step", steps[0]).into(), Part::Left(22.), Role::Ok),
            (("step", steps[2]).into(), Part::Left(22.), Role::Accent),
            (("thought", thoughts[0]).into(), Part::Left(22.), Role::Hint),
            (("queued", 0usize).into(), Part::Left(22.), Role::Hint),
        ],
    );
    let began = Instant::now();
    for _ in 0..5 {
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
    eprintln!("a frame of the Working board: {:?}", began.elapsed() / 5);
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-working", dark),
    );
    let places = Places {
        count,
        works: &works,
    };
    clicks(&mut cx, handle, &session_view, &places, out, dark);
}

/// Where the Working board's rows are, as it was drawn.
struct Places<'a> {
    /// The transcript's rows.
    count: usize,
    /// The rows of its folded works.
    works: &'a [usize],
}

/// What a click does on the Working board: a folded work opens into its rows
/// and shuts again from its own row, the three reads open into three,
/// an edit shows its diff, a queued message edits or goes.
fn clicks(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    places: &Places<'_>,
    out: &Path,
    dark: bool,
) {
    let Places { count, works } = *places;
    let click = |cx: &mut HeadlessAppContext, id: gpui_kit::ElementId| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.click(id, cx);
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();
    };
    let rows =
        |cx: &mut HeadlessAppContext| cx.update(|cx| session_view.read(cx).transcript.row_count());
    let before = rows(cx);
    click(cx, ("work", works[0]).into());
    assert_eq!(
        rows(cx),
        before + 4,
        "its four rows came in, in place: a read, a line, two reads"
    );
    assert_eq!(
        cx.update_window(handle.into(), |_, window, _| window
            .try_find(("work", works[0]))
            .and_then(|found| found.expanded()))
            .unwrap(),
        Some(true),
        "the work row says it is open"
    );
    assert!(
        has(cx, handle, ("user", 0usize)),
        "its message stays where it was"
    );
    // The reader was at the end and is held there: the rows the work opened
    // pushed the running step below the window, so the way back is offered
    // (§9.4). Its button fades in over 200 ms of the window's clock, which a
    // board holds still, so the picture does not show it.
    assert!(
        cx.update(|cx| session_view
            .read(cx)
            .transcript
            .list()
            .read(cx)
            .is_scrolled_up()),
        "the reader is held above the end, and the way back is offered"
    );
    // The rows of the work stand behind a 1 px rule, between the message and
    // the answer, in place of a band.
    capture(
        cx,
        handle,
        out,
        &crate::golden::named("app-working-unfolded", dark),
    );
    click(cx, ("work", works[0]).into());
    assert_eq!(rows(cx), before, "a click on its row shuts it again");

    let fold = rows_of(cx, handle, "fold", count)[0];
    click(cx, ("fold", fold).into());
    assert_eq!(
        cx.update_window(handle.into(), |_, window, _| window
            .try_find(("fold", fold))
            .and_then(|found| found.expanded()))
            .unwrap(),
        Some(true),
        "the reads are open"
    );
    assert_eq!(rows(cx), before + 3, "three reads, each a row");
    click(cx, ("fold", fold).into());
    assert_eq!(rows(cx), before);

    let edit = rows_of(cx, handle, "step", count + 3)[0];
    assert!(!has(cx, handle, ("diff", edit)));
    click(cx, ("diff-toggle", edit).into());
    assert!(
        has(cx, handle, ("diff", edit)),
        "the chevron shows the diff"
    );
    click(cx, ("diff-toggle", edit).into());
    assert!(!has(cx, handle, ("diff", edit)));
    assert!(
        !cx.update(|cx| session_view.read(cx).pane_open()),
        "the chevron does not open the pane"
    );

    click(cx, ("remove-queued", 0usize).into());
    assert!(
        !has(cx, handle, ("queued", 0usize)),
        "the queued message is gone"
    );
    assert_eq!(
        cx.update(|cx| session_view.read(cx).queued_messages().len()),
        0
    );
}

/// The `chunk`th fifty of the 2000 steps: an edit, a run and two reads, over
/// and over.
fn fifty_steps(chunk: usize) -> Vec<AgentEvent> {
    let mut events = Vec::new();
    for n in 0..50 {
        let id = format!("s{chunk}-{n}");
        let at = chunk * 50 + n;
        match at % 4 {
            0 => {
                events.push(edit(&id, &format!("src/module_{}.rs", at / 4)));
                events.push(edit_end(
                    &id,
                    &format!("src/module_{}.rs", at / 4),
                    &"let a = 1;\n".repeat(120),
                    &"let a = 2;\n".repeat(120),
                ));
            }
            1 => {
                events.push(run(&id, &format!("cargo test module_{at}")));
                events.push(run_end(&id));
            }
            _ => {
                events.push(read(&id, &format!("src/module_{}.rs", at / 4)));
                events.push(read_end(&id, 120));
                // A read between two others would fold; keep them apart.
            }
        }
    }
    events
}

/// Two thousand steps in one turn: the list holds them as rows, draws the
/// few in view, and a frame costs about the same at the top, the middle and
/// the end. What it measures is written to stderr.
pub(crate) fn two_thousand_steps(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut session_view = None;
    let handle = open(&mut cx, 1100., repo(), &mut session_view);
    let session_view = session_view.unwrap();
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn("run the whole suite", cx);
        });
    });
    let build = Instant::now();
    for chunk in 0..40 {
        let events = fifty_steps(chunk);
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| session_view.apply_events(events, cx));
        });
    }
    eprintln!("2000 steps applied in {:?}", build.elapsed());
    let frame = |cx: &mut HeadlessAppContext| {
        let began = Instant::now();
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        began.elapsed()
    };
    let _ = frame(&mut cx);
    // What one more streamed word of the answer costs at the end of 2000
    // steps, all of it: the event applied, the reducer's turns read, the
    // frame and the plan made (`sync`, which runs in the frame) and the list
    // drawn.
    let mut event_worst = Duration::ZERO;
    let mut event_total = Duration::ZERO;
    for word in 0..10 {
        let began = Instant::now();
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| {
                session_view.apply_events(vec![text(&format!("word{word} "))], cx);
            });
        });
        let _ = frame(&mut cx);
        let spent = began.elapsed();
        event_worst = event_worst.max(spent);
        event_total += spent;
    }
    eprintln!(
        "one streamed event, applied and drawn: mean {:?}, worst {event_worst:?}",
        event_total / 10
    );
    let list = cx.update(|cx| session_view.read(cx).transcript.list().clone());
    let rows = cx.update(|cx| session_view.read(cx).transcript.row_count());
    eprintln!("{rows} rows");
    assert!(rows >= 1_500, "the steps are rows: {rows}");
    let mut worst = Duration::ZERO;
    let mut total = Duration::ZERO;
    let mut frames = 0u32;
    for position in [0usize, rows / 4, rows / 2, 3 * rows / 4, rows - 1] {
        cx.update(|cx| {
            list.update(cx, |list, cx| {
                list.scroll_to_item(position, cx);
            });
        });
        // A few frames at each place: the first measures rows that were not
        // in view.
        for _ in 0..4 {
            let spent = frame(&mut cx);
            worst = worst.max(spent);
            total += spent;
            frames += 1;
        }
    }
    eprintln!(
        "{frames} frames at five places in 2000 steps: mean {:?}, worst {worst:?}",
        total / frames
    );
    assert!(
        worst < Duration::from_millis(100),
        "a frame in a long session stays well inside a second: {worst:?}"
    );
    capture(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-2000-steps", dark),
    );
    // The same streamed word with the pane open on the last step, its
    // facts read from the running turn's trace.
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| session_view.expand(window, cx));
    })
    .unwrap();
    let _ = frame(&mut cx);
    let mut pane_worst = Duration::ZERO;
    let mut pane_total = Duration::ZERO;
    for word in 0..10 {
        let began = Instant::now();
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| {
                session_view.apply_events(vec![text(&format!("more{word} "))], cx);
            });
        });
        let _ = frame(&mut cx);
        let spent = began.elapsed();
        pane_worst = pane_worst.max(spent);
        pane_total += spent;
    }
    eprintln!(
        "one streamed event with the pane on the last step: mean {:?}, worst {pane_worst:?}",
        pane_total / 10
    );
}
