//! The text size: a row and a box at the largest, a live change, the select and the keys.

use super::*;

/// The height of the element `id`, drawn.
fn height_of(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, id: &'static str) -> f32 {
    cx.update_window(handle.into(), |_, window, _| {
        window.find(id).bounds().size.height.as_f32()
    })
    .unwrap()
}

/// At the largest text size, put in force while the page is open, a settings
/// row holds its name and its words, a text box is as tall as a control and
/// the library's own box (the font select, in rems) fits inside one.
pub(crate) fn at_the_largest_size_a_row_and_an_input_box_hold_their_line(
    mut cx: HeadlessAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let (handle, _, _) = open(&mut cx, dir.path());
    let row_at_default = height_of(&mut cx, handle, "appearance-font");
    assert_eq!(
        height_of(&mut cx, handle, "Accent-box"),
        space::control(TextSize::DEFAULT)
    );
    set_size(&mut cx, handle, 17);
    let size = TextSize::MAX;

    let row = height_of(&mut cx, handle, "appearance-font");
    let lines = TextRole::Ui.line_at(size) + TextRole::Meta.line_at(size);
    assert!(
        row >= lines,
        "the row is {row} tall for a name and its words of {lines}"
    );
    assert!(
        row > row_at_default,
        "{row} is no taller than {row_at_default}"
    );

    let input = height_of(&mut cx, handle, "Accent-box");
    assert_eq!(input, space::control(size), "a box is a control tall");
    let select = height_of(&mut cx, handle, "appearance-font-select");
    let rem = cx.update(|cx| theme::rem(cx));
    assert_eq!(select, 2. * rem, "the library's box is two rems");
    assert!(
        select <= input,
        "the select is {select} tall in a {input} control"
    );
    assert!(
        TextRole::Ui.line_at(size) <= input,
        "a Ui line fits a control"
    );

    // A section's name in the list is cut short, not drawn past the list's
    // edge: "Editor and notifications" is wider than the list at 17.
    let mut checked = 0;
    for section in NavSection::ALL {
        let ends = cx
            .update_window(handle.into(), |_, window, _| {
                let row = window.try_find(("settings-section", section as usize))?;
                let name = window.try_find(("settings-section-name", section as usize))?;
                Some((
                    row.bounds().right().as_f32(),
                    name.bounds().right().as_f32(),
                ))
            })
            .unwrap();
        if let Some((row, name)) = ends {
            checked += 1;
            assert!(
                name <= row,
                "{} runs past its row: {name} past {row}",
                section.name()
            );
        }
    }
    assert!(checked >= 10, "{checked} section names were drawn");
}

/// The rows of the transcript, top to bottom, as (kind, top, bottom).
fn transcript_rows(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    count: usize,
) -> Vec<(&'static str, f32, f32)> {
    let mut found = Vec::new();
    for kind in ["answer", "step"] {
        for at in rows_of(cx, handle, kind, count) {
            let bounds = cx
                .update_window(handle.into(), |_, window, _| {
                    window.find((kind, at)).bounds()
                })
                .unwrap();
            found.push((kind, bounds.top().as_f32(), bounds.bottom().as_f32()));
        }
    }
    found.sort_by(|left, right| left.1.total_cmp(&right.1));
    found
}

/// No row starts above the foot of the one before it.
fn assert_apart(rows: &[(&'static str, f32, f32)], when: &str) {
    for pair in rows.windows(2) {
        assert!(
            pair[1].1 >= pair[0].2 - 0.5,
            "{when}: a {} row ({:.1}..{:.1}) runs into the {} row after it ({:.1}..{:.1})",
            pair[0].0,
            pair[0].1,
            pair[0].2,
            pair[1].0,
            pair[1].1,
            pair[1].2
        );
    }
}

/// A text size changed while a conversation is on show: the transcript
/// measures its rows again, so none overlaps the next and the answers are as
/// tall as their larger text; the composer's editor lays its lines out at the
/// new line and its box follows.
pub(crate) fn a_live_size_change_is_measured_again(mut cx: HeadlessAppContext) {
    let paragraph = "The answer is a paragraph long enough to fill the line it is on, and then it wraps, which it can only do at the column's edge. It goes on a little longer so that the next size has more to wrap. ";
    let beats = vec![Beat::Events(vec![
        read("c1", "clients/cli/src/tui/mod.rs"),
        read_end("c1", 12),
        text(paragraph),
        read("c2", "clients/app/src/theme.rs"),
        read_end("c2", 40),
        text(paragraph),
    ])];
    let (handle, session_view) = markdown::open(&mut cx, 1100., 900., beats);
    for _ in 0..3 {
        frame(&mut cx, handle);
    }
    let count = cx.update(|cx| session_view.read(cx).transcript.row_count());
    let before = transcript_rows(&mut cx, handle, count);
    assert!(before.len() >= 3, "{before:?}");
    assert_apart(&before, "at 14");
    let words = |rows: &[(&'static str, f32, f32)]| {
        rows.iter()
            .filter(|row| row.0 == "answer")
            .map(|row| row.2 - row.1)
            .sum::<f32>()
    };

    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_composer_text("one\ntwo\nthree", window, cx);
        });
    })
    .unwrap();
    frame(&mut cx, handle);
    frame(&mut cx, handle);
    let composer = height_of(&mut cx, handle, "composer");
    let line = cx.update(|cx| session_view.read(cx).composer_row_height(cx));
    assert_eq!(line, Some(TextRole::Body.line_at(TextSize::DEFAULT)));

    // The row count has not changed; the heights have.
    set_size(&mut cx, handle, 17);
    let after = transcript_rows(&mut cx, handle, count);
    assert!(after.len() >= 2, "{after:?}");
    assert_apart(&after, "after 14 to 17");
    assert!(
        words(&after) / after.iter().filter(|row| row.0 == "answer").count() as f32
            > words(&before) / before.iter().filter(|row| row.0 == "answer").count() as f32,
        "an answer is taller at 17: {before:?} then {after:?}"
    );
    // And back: the rows shrink to what they were.
    set_size(&mut cx, handle, 14);
    let back = transcript_rows(&mut cx, handle, count);
    assert_apart(&back, "after 17 to 14");
    assert_eq!(back.len(), before.len());
    assert!(
        (words(&back) - words(&before)).abs() < 1.,
        "{before:?} then {back:?}"
    );

    // The composer: the editor's line is the new `Body` line, and the box is
    // three of them taller than it was.
    set_size(&mut cx, handle, 17);
    let large = TextSize::MAX;
    let line = cx.update(|cx| session_view.read(cx).composer_row_height(cx));
    assert_eq!(
        line,
        Some(TextRole::Body.line_at(large)),
        "the editor lays out at 28"
    );
    let grown = height_of(&mut cx, handle, "composer") - composer;
    let wanted = 3. * (TextRole::Body.line_at(large) - TextRole::Body.line_at(TextSize::DEFAULT));
    assert!(
        (grown - wanted).abs() < 1.,
        "the box grew by {grown}, three lines should grow it by {wanted}"
    );
}

/// A text size changed while the reader is scrolled up in a conversation
/// taller than the window: the row at the top of the view keeps the reader's
/// place in it by proportion, so it is still cut at the same fraction of its
/// new height. The list does that only when it is told to measure its rows
/// again (it draws the rows in view afresh on every frame, but not what is
/// above and below, nor the place in the row at the top).
pub(crate) fn a_live_size_change_keeps_the_reader_in_the_row_at_the_top(
    mut cx: HeadlessAppContext,
) {
    let paragraph = "The answer is a paragraph long enough to fill the line it is on, and then it wraps, which it can only do at the column's edge. It goes on a little longer so that the next size has more to wrap. ";
    let mut events = Vec::new();
    for at in 0..6 {
        let id = format!("c{at}");
        events.push(read(&id, "clients/app/src/theme.rs"));
        events.push(read_end(&id, 12 + at));
        events.push(text(&paragraph.repeat(8)));
    }
    let (handle, session_view) = markdown::open(&mut cx, 1100., 600., vec![Beat::Events(events)]);
    for _ in 0..3 {
        frame(&mut cx, handle);
    }
    let count = cx.update(|cx| session_view.read(cx).transcript.row_count());

    // The rows in view, as (kind, index, top, bottom), and the view's top.
    let rows = |cx: &mut HeadlessAppContext| {
        let mut found = Vec::new();
        for kind in ["answer", "step"] {
            for at in rows_of(cx, handle, kind, count) {
                let bounds = cx
                    .update_window(handle.into(), |_, window, _| {
                        window.find((kind, at)).bounds()
                    })
                    .unwrap();
                found.push((kind, at, bounds.top().as_f32(), bounds.bottom().as_f32()));
            }
        }
        found.sort_by(|left, right| left.2.total_cmp(&right.2));
        let top = cx
            .update_window(handle.into(), |_, window, _| {
                window.find("transcript").bounds().top().as_f32()
            })
            .unwrap();
        (found, top)
    };
    let (shown, _) = rows(&mut cx);
    let first = shown.iter().map(|row| row.1).min().expect("rows in view");
    assert!(
        first >= 4,
        "the conversation is taller than the window: row {first} of {count} is the first in view"
    );

    // Scroll up from the end until an answer is cut by the top of the view.
    let mut cut = None;
    for _ in 0..40 {
        cx.update_window(handle.into(), |_, window, cx| {
            window.scroll(
                "transcript",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(40.))),
                cx,
            );
        })
        .unwrap();
        frame(&mut cx, handle);
        let (shown, top) = rows(&mut cx);
        cut = shown
            .iter()
            .find(|row| row.0 == "answer" && row.2 < top - 60. && row.3 > top + 100.)
            .copied();
        if cut.is_some() {
            break;
        }
    }
    let (_, at, was_top, was_bottom) = cut.expect("an answer cut by the top of the view");
    let (_, view) = rows(&mut cx);
    let cut_by = view - was_top;
    assert!(cut_by > 60., "{cut_by} of the row is above the view");

    set_size(&mut cx, handle, 17);
    let (shown, view) = rows(&mut cx);
    let (_, _, now_top, now_bottom) = *shown
        .iter()
        .find(|row| row.0 == "answer" && row.1 == at)
        .expect("the same answer is still in view");
    assert!(
        now_bottom - now_top > (was_bottom - was_top) + 20.,
        "the answer is taller at 17: {was_top}..{was_bottom} then {now_top}..{now_bottom}"
    );
    let now_cut_by = view - now_top;
    let grew = (now_bottom - now_top) / (was_bottom - was_top);
    assert!(
        now_cut_by > cut_by * (1. + (grew - 1.) / 2.),
        "the reader stays at the same fraction of the row: {cut_by} of {} above the view \
         before, {now_cut_by} of {} after",
        was_bottom - was_top,
        now_bottom - now_top
    );
}

/// The Font size select showing `words` now (`Default · 14 px`, `16 px`).
fn size_shown(cx: &mut HeadlessAppContext, settings: &Entity<SettingsSheet>) -> Option<String> {
    cx.update(|cx| settings.read(cx).size_shown(cx))
}

/// The Font size row is a select: `Default · 14 px`, then 13 to 17 px. Taking
/// a size puts it in force and saves it (the window's rem, the look and the
/// saved `font_size` follow) without a word in the status line; `Default · 14
/// px` and `14 px` both give the default, which writes nothing, and the
/// select shows `Default · 14 px` again.
pub(crate) fn the_font_size_is_a_select(mut cx: HeadlessAppContext) {
    const SELECT: &str = "appearance-size-select";
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    let rem = |cx: &mut HeadlessAppContext| cx.update(|cx| theme::rem(cx));
    let shown = |cx: &mut HeadlessAppContext| size_shown(cx, &settings);
    assert_eq!(shown(&mut cx).as_deref(), Some("Default · 14 px"));
    assert_eq!(rem(&mut cx), TextSize::DEFAULT.rem());
    for gone in [
        "appearance-size-smaller",
        "appearance-size-larger",
        "appearance-size-value",
        "appearance-size-reset",
    ] {
        assert!(!has(&mut cx, handle, gone), "{gone} is no more");
    }
    let said_before = status(&mut cx, &settings);

    // 16 px, taken from the list (Default, 13, 14, 15, 16, 17): saved and
    // drawn, and the window's text follows.
    pick(&mut cx, handle, SELECT, 0, 4);
    let size = TextSize::new(16).unwrap();
    assert_eq!(look(&mut cx).size(), size);
    assert_eq!(tokens(&mut cx).size, size);
    assert_eq!(rem(&mut cx), size.rem());
    assert_eq!(shown(&mut cx).as_deref(), Some("16 px"));
    assert_eq!(saved(&saver).expect("saved").font_size, Some(16));

    // 17 px, then 13 px.
    pick(&mut cx, handle, SELECT, 4, 5);
    assert_eq!(look(&mut cx).size(), TextSize::MAX);
    assert_eq!(shown(&mut cx).as_deref(), Some("17 px"));
    pick(&mut cx, handle, SELECT, 5, 1);
    assert_eq!(look(&mut cx).size(), TextSize::MIN);
    assert_eq!(rem(&mut cx), TextSize::MIN.rem());
    assert_eq!(shown(&mut cx).as_deref(), Some("13 px"));
    assert_eq!(saved(&saver).expect("saved").font_size, Some(13));

    // The size already in force, taken again, changes nothing, and hands
    // nothing to the writer: a save of the same look would leave the settings
    // as they were, so only the writer's count can tell.
    let writes = || saver.with_docs(|_, _, writer| writer.saves());
    let (held, written) = ((look(&mut cx), saved(&saver)), writes());
    pick(&mut cx, handle, SELECT, 1, 1);
    assert_eq!((look(&mut cx), saved(&saver)), held);
    assert_eq!(writes(), written, "no save was handed to the writer");
    assert_eq!(shown(&mut cx).as_deref(), Some("13 px"));

    // The size is the look's own: a preset chosen after it keeps it.
    choose(&mut cx, handle, "appearance-preset", 1);
    assert_eq!(look(&mut cx).size(), TextSize::MIN);
    assert_eq!(saved(&saver).expect("saved").font_size, Some(13));

    // `14 px` is the default: nothing is written, and the select says so.
    pick(&mut cx, handle, SELECT, 1, 2);
    assert_eq!(look(&mut cx).size(), TextSize::DEFAULT);
    assert_eq!(rem(&mut cx), TextSize::DEFAULT.rem());
    assert_eq!(
        saved(&saver).expect("the preset is saved").font_size,
        None,
        "the default is not written"
    );
    assert_eq!(shown(&mut cx).as_deref(), Some("Default · 14 px"));

    // `14 px` taken at the default changes nothing and the select goes back
    // to `Default · 14 px`.
    let (held, written) = ((look(&mut cx), saved(&saver)), writes());
    pick(&mut cx, handle, SELECT, 0, 2);
    assert_eq!((look(&mut cx), saved(&saver)), held);
    assert_eq!(writes(), written, "no save was handed to the writer");
    assert_eq!(shown(&mut cx).as_deref(), Some("Default · 14 px"));

    // `Default · 14 px` from 15 puts 14 back and writes nothing.
    pick(&mut cx, handle, SELECT, 0, 3);
    assert_eq!(shown(&mut cx).as_deref(), Some("15 px"));
    pick(&mut cx, handle, SELECT, 3, 0);
    assert_eq!(look(&mut cx).size(), TextSize::DEFAULT);
    assert_eq!(saved(&saver).expect("saved").font_size, None);
    assert_eq!(shown(&mut cx).as_deref(), Some("Default · 14 px"));

    // None of it said anything of the size, nor of anything else.
    assert_eq!(
        status(&mut cx, &settings),
        said_before,
        "the status line stays out of it"
    );
}

/// `⌘=`, `⌘−` and `⌘0` with the Settings sheet up put the text size in force
/// and save it, and the Font size select follows them (`Default · 14 px` at
/// the default), with nothing said in the status line; at an end they do
/// nothing.
pub(crate) fn the_text_size_keys_work_over_the_settings_sheet(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (handle, settings, saver) = open(&mut cx, dir.path());
    let shown = |cx: &mut HeadlessAppContext| size_shown(cx, &settings);
    assert_eq!(shown(&mut cx).as_deref(), Some("Default · 14 px"));
    let said_before = status(&mut cx, &settings);
    chord(&mut cx, handle, "cmd-=");
    assert_eq!(look(&mut cx).size().px(), 15);
    assert_eq!(saved(&saver).expect("saved").font_size, Some(15));
    assert_eq!(
        shown(&mut cx).as_deref(),
        Some("15 px"),
        "the page shows it"
    );

    chord(&mut cx, handle, "cmd-=");
    chord(&mut cx, handle, "cmd-=");
    assert_eq!(look(&mut cx).size(), TextSize::MAX);
    assert_eq!(shown(&mut cx).as_deref(), Some("17 px"));
    let held = (look(&mut cx), saved(&saver));
    chord(&mut cx, handle, "cmd-=");
    assert_eq!((look(&mut cx), saved(&saver)), held, "17 is the largest");
    assert_eq!(shown(&mut cx).as_deref(), Some("17 px"));

    chord(&mut cx, handle, "cmd-0");
    assert_eq!(look(&mut cx).size(), TextSize::DEFAULT);
    assert_eq!(saved(&saver), None, "the default is not written");
    assert_eq!(shown(&mut cx).as_deref(), Some("Default · 14 px"));
    let held = (look(&mut cx), saved(&saver));
    chord(&mut cx, handle, "cmd-0");
    assert_eq!(
        (look(&mut cx), saved(&saver)),
        held,
        "Reset at the default does nothing"
    );

    chord(&mut cx, handle, "cmd--");
    assert_eq!(look(&mut cx).size(), TextSize::MIN);
    assert_eq!(saved(&saver).expect("saved").font_size, Some(13));
    assert_eq!(shown(&mut cx).as_deref(), Some("13 px"));
    let held = (look(&mut cx), saved(&saver));
    chord(&mut cx, handle, "cmd--");
    assert_eq!((look(&mut cx), saved(&saver)), held, "13 is the smallest");
    assert_eq!(shown(&mut cx).as_deref(), Some("13 px"));

    // Down from the select's own choice: a key after a pick moves from it.
    pick(&mut cx, handle, "appearance-size-select", 1, 4);
    assert_eq!(look(&mut cx).size().px(), 16);
    chord(&mut cx, handle, "cmd--");
    assert_eq!(shown(&mut cx).as_deref(), Some("15 px"));
    assert_eq!(
        status(&mut cx, &settings),
        said_before,
        "the status line stays out of it"
    );
}

/// The same keys with no sheet up: the window's own look is put in force and
/// written to the user's config, by the saver the window holds.
pub(crate) fn the_text_size_keys_work_without_a_sheet(mut cx: HeadlessAppContext) {
    use lulu_app::views::Env;

    cx.update(lulu_app::keymap::bind);
    let home = tempfile::tempdir().unwrap();
    let folder = crate::sessions::folder("text-size-keys");
    let memory = Arc::new(capability_memory::MemoryCapability::with_file_backend(
        home.path().join("sessions"),
    ));
    let saver = Arc::new(Saver::new(
        agent::Config::default(),
        agent::Config::default(),
        agent::config_writer::ConfigWriter::new(home.path().join("config.yaml")),
    ));
    let fleet = lulu_app::fleet::Fleet::new(
        Arc::clone(&memory),
        capability_mcp::McpCapability::shared(),
        Arc::clone(&saver),
        agent::StorageDirs::at(home.path()),
        &folder,
    );
    let env = Env {
        fleet,
        bridge: lulu_app::bridge::Bridge::new().unwrap(),
        memory: memory.session_memory(),
        saver: Arc::clone(&saver),
        state_path: None,
    };
    let (handle, _, _) = crate::kept::launch(
        &mut cx,
        Some(env),
        lulu_app::window_state::WindowState::default(),
        &folder,
    );
    frame(&mut cx, handle);
    let file = home.path().join("config.yaml");
    let written = |cx: &mut HeadlessAppContext, words: &str| {
        wait_until(cx, words, |_| {
            std::fs::read_to_string(&file).is_ok_and(|text| text.contains(words))
        });
    };

    chord(&mut cx, handle, "cmd-=");
    assert_eq!(look(&mut cx).size().px(), 15);
    assert_eq!(tokens(&mut cx).size.px(), 15);
    assert_eq!(saved(&saver).expect("saved").font_size, Some(15));
    written(&mut cx, "font_size: 15");

    for _ in 0..3 {
        chord(&mut cx, handle, "cmd-=");
    }
    assert_eq!(look(&mut cx).size(), TextSize::MAX, "17 is the largest");
    assert_eq!(saved(&saver).expect("saved").font_size, Some(17));

    chord(&mut cx, handle, "cmd-0");
    assert_eq!(look(&mut cx).size(), TextSize::DEFAULT);
    assert_eq!(saved(&saver), None);
    wait_until(&mut cx, "the default to be written", |_| {
        std::fs::read_to_string(&file).is_ok_and(|text| !text.contains("font_size"))
    });

    for _ in 0..2 {
        chord(&mut cx, handle, "cmd--");
    }
    assert_eq!(look(&mut cx).size(), TextSize::MIN, "13 is the smallest");
    assert_eq!(saved(&saver).expect("saved").font_size, Some(13));
    written(&mut cx, "font_size: 13");
}
