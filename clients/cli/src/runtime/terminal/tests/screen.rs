//! Terminal tests of the cursor, the screens, the viewport, `insert_before` and one write a frame.

use super::*;

/// The detail view's screen (§9.15): the alternate screen, all of it the
/// viewport; leaving it puts the inline viewport back where it was, its
/// rows cleared for a whole repaint.
#[test]
fn the_alternate_screen_keeps_the_inline_viewport() {
    let mut term = InlineTerminal::with_options(CaptureBackend::new(80, 30)).unwrap();
    let inline = Rect::new(0, 20, 80, 6);
    term.set_viewport_area(inline);
    term.leave_alternate_screen().unwrap();
    assert!(
        !term.backend().written().contains("\x1b[?1049l"),
        "not shown: nothing to leave"
    );

    term.show_alternate_screen().unwrap();
    assert!(term.in_alternate_screen());
    assert!(term.backend().written().contains("\x1b[?1049h"));
    assert_eq!(term.viewport_area(), Rect::new(0, 0, 80, 30));
    assert_eq!(term.current_buffer().area, Rect::new(0, 0, 80, 30));
    // Every frame asks again; the same screen changes nothing.
    let before = term.backend().written().len();
    term.show_alternate_screen().unwrap();
    assert_eq!(term.backend().written().len(), before);
    assert_eq!(term.backend().written().matches("\x1b[?1049h").count(), 1);
    // A resized screen is taken whole.
    term.backend_mut().resize(100, 40);
    term.show_alternate_screen().unwrap();
    assert_eq!(term.viewport_area(), Rect::new(0, 0, 100, 40));

    term.backend_mut().resize(80, 30);
    term.leave_alternate_screen().unwrap();
    assert!(!term.in_alternate_screen());
    // Its rows are cleared with the frame that follows.
    term.send().unwrap();
    let cleared: Vec<String> = (20..30)
        .map(|y| format!("\x1b[{};1H\x1b[2K", y + 1))
        .collect();
    assert!(
        term.backend().written().ends_with(&cleared.concat()),
        "its rows are cleared: {:?}",
        term.backend().written()
    );
    assert_eq!(term.viewport_area(), inline, "back where it was");
    assert_eq!(term.previous_buffer().area, inline);

    // On a screen that shrank meanwhile, as low as it still fits.
    term.show_alternate_screen().unwrap();
    term.backend_mut().resize(60, 22);
    term.leave_alternate_screen().unwrap();
    assert_eq!(term.viewport_area(), Rect::new(0, 16, 60, 6));

    // Clearing the screen (a queued `/clear`) or rebuilding scrollback is
    // the main screen's business: the alternate one is left first.
    for clear in [
        InlineTerminal::clear_and_anchor_top,
        InlineTerminal::clear_scrollback_and_anchor_top,
    ] {
        term.show_alternate_screen().unwrap();
        let mark = term.backend().written().len();
        clear(&mut term).unwrap();
        assert!(!term.in_alternate_screen());
        let after = term.backend().written()[mark..].to_string();
        let left = after.find("\x1b[?1049l").expect("left");
        assert!(left < after.find("\x1b[2J").expect("cleared"), "{after:?}");
    }
}

fn dark_cursor() -> String {
    use crate::theme::{Background, Depth, Theme};
    cursor::set_sequence(&Theme::new(
        Background::Dark,
        Depth::TrueColor,
        agent::config::DiffPalette::Standard,
    ))
}

/// Setup gives a terminal lulu's cursor, a blinking accent block, with the
/// first viewport; a stdout that is no terminal keeps its own.
#[test]
fn the_setup_path_sets_the_cursor_on_a_terminal_only() {
    let theme = crate::theme::Theme::default();
    let mut term = InlineTerminal::with_options(CaptureBackend::new(80, 30)).unwrap();
    lifecycle::start(&mut term, &theme, true).unwrap();
    let written = term.backend().written();
    assert!(
        written.starts_with("\x1b[1 q\x1b]12;#FF7033\x07"),
        "{written:?}"
    );
    assert_eq!(term.viewport_area(), Rect::new(0, 0, 80, 5));

    let mut term = InlineTerminal::with_options(CaptureBackend::new(80, 30)).unwrap();
    lifecycle::start(&mut term, &theme, false).unwrap();
    assert!(!term.backend().written().contains(" q"));
    assert!(!term.backend().written().contains("\x1b]12;"));
    assert_eq!(term.viewport_area(), Rect::new(0, 0, 80, 5));
}

/// Every way out gives the user's cursor back, shape and colour: a quit
/// (`teardown`, from the conversation or the detail view), and the signal
/// path and the panic hook (`restore`).
#[test]
fn every_way_out_gives_the_users_cursor_back() {
    let restored = cursor::restore_sequence();
    assert!(restored.contains("\x1b[0 q") && restored.contains("\x1b]112\x07"));

    for detail_view in [false, true] {
        let mut term = InlineTerminal::with_options(CaptureBackend::new(80, 30)).unwrap();
        term.set_cursor_style(dark_cursor()).unwrap();
        if detail_view {
            term.show_alternate_screen().unwrap();
        }
        let mark = term.backend().written().len();
        teardown(&mut term).unwrap();
        let after = term.backend().written()[mark..].to_string();
        let at = after.rfind(&restored).expect("restored on quit");
        if detail_view {
            assert!(after.find("\x1b[?1049l").expect("left") < at, "{after:?}");
        }
    }

    let mut out = Vec::new();
    lifecycle::restore(&mut out).unwrap();
    assert!(
        String::from_utf8_lossy(&out).contains(&restored),
        "restored on a signal or a panic"
    );
}

/// The detail view's screen keeps lulu's cursor: it is sent again on
/// entering and on leaving, as some terminals keep a cursor per screen.
#[test]
fn switching_screens_keeps_the_cursor() {
    let set = dark_cursor();
    let mut term = InlineTerminal::with_options(CaptureBackend::new(80, 30)).unwrap();
    term.set_cursor_style(set.clone()).unwrap();
    assert_eq!(term.backend().written(), set);

    term.show_alternate_screen().unwrap();
    let entered = format!("\x1b[?1049h{set}");
    assert!(term.backend().written().contains(&entered));

    term.leave_alternate_screen().unwrap();
    let left = format!("\x1b[?1049l{set}");
    assert!(term.backend().written().contains(&left));
}

#[test]
fn set_viewport_area_resizes_both_buffers() {
    let mut term = InlineTerminal::with_options(CaptureBackend::new(20, 10)).unwrap();
    term.set_viewport_area(Rect::new(0, 5, 20, 5));
    assert_eq!(term.viewport_area(), Rect::new(0, 5, 20, 5));
    assert_eq!(term.current_buffer().area, Rect::new(0, 5, 20, 5));
    assert_eq!(term.previous_buffer().area, Rect::new(0, 5, 20, 5));

    // Grow it.
    term.set_viewport_area(Rect::new(0, 3, 20, 7));
    assert_eq!(term.viewport_area(), Rect::new(0, 3, 20, 7));
    assert_eq!(term.current_buffer().area, Rect::new(0, 3, 20, 7));
    assert_eq!(term.previous_buffer().area, Rect::new(0, 3, 20, 7));
}

#[test]
fn insert_before_shifts_viewport_when_not_at_bottom() {
    let mut term = InlineTerminal::with_options(CaptureBackend::new(20, 10)).unwrap();
    // Viewport in the middle of the screen.
    term.set_viewport_area(Rect::new(0, 4, 20, 3));
    let lines = vec![Line::from("one"), Line::from("two")];
    insert_before(&mut term, lines).unwrap();
    // Viewport.y should have shifted down by 2.
    assert_eq!(term.viewport_area().y, 6);
    assert_eq!(term.viewport_area().height, 3);
}

#[test]
fn insert_before_emits_every_row_when_content_exceeds_screen() {
    // M8: the resize rebuild (`reflow_now` → `emit_wrapped` →
    // `insert_before`) must push EVERY retained row into scrollback even
    // when the transcript is taller than the screen. A short screen with
    // the viewport anchored at the top is the exact geometry
    // `clear_scrollback_and_anchor_top` leaves behind before a reflow;
    // the rows that don't fit on screen must scroll into native
    // scrollback rather than being dropped on the floor (the ED3 purge
    // already wiped the old copy, so a dropped row is gone for good).
    let mut term = InlineTerminal::with_options(CaptureBackend::new(20, 6)).unwrap();
    term.set_viewport_area(Rect::new(0, 0, 20, 2));
    let lines: Vec<Line<'static>> = (0..10).map(|i| Line::from(format!("L{i:02}"))).collect();
    insert_before(&mut term, lines).unwrap();
    term.send().unwrap();

    let written = String::from_utf8_lossy(&term.backend().output);
    for i in 0..10 {
        assert!(
            written.contains(&format!("L{i:02}")),
            "row L{i:02} was dropped from the scrollback emit (only {} bytes written)",
            term.backend().output.len()
        );
    }
}

#[test]
fn insert_before_never_prints_terminal_controls_from_a_tool_result() {
    use crate::turn::render::block_to_lines;
    use crate::turn::{ToolStatus, TurnBlock};

    // A tool result that tries to retitle the window and clear the screen.
    // A failed step prints its error (§9.6), so the result reaches the rows.
    let summary = "listing\x1b]0;x\x07 done\x1b[2J ok";
    let result = serde_json::json!({ "code": "error", "error": summary }).to_string();
    let block = TurnBlock::ToolCall {
        label: crate::registration::label_of("bash", &serde_json::json!({ "command": "ls" })),
        call_id: "call-1".to_string(),
        name: "bash".to_string(),
        args: serde_json::json!({ "command": "ls" }),
        status: ToolStatus::Error,
        result: Some(result),
        progress: agent::turn::Progress::default(),
        elapsed_ms: Some(12),
    };

    let mut term = InlineTerminal::with_options(CaptureBackend::new(80, 10)).unwrap();
    term.set_viewport_area(Rect::new(0, 7, 80, 3));
    insert_before(&mut term, block_to_lines(&block, 80)).unwrap();
    term.send().unwrap();

    let written = String::from_utf8_lossy(&term.backend().output);
    assert!(!written.contains("\x1b]0;x\x07"), "{written:?}");
    assert!(!written.contains("\x1b[2J"), "{written:?}");
    assert!(!written.contains('\x07'), "{written:?}");
    // The visible remainder is still shown, escape bytes removed.
    assert!(written.contains("listing]0;x done[2J ok"), "{written:?}");
}

#[test]
fn insert_before_strips_controls_from_lines_that_skipped_the_block_renderer() {
    // Defense in depth: a line handed straight to the scroll path (no
    // `block_to_lines` in front) is still scrubbed before `Print`.
    let mut term = InlineTerminal::with_options(CaptureBackend::new(40, 6)).unwrap();
    term.set_viewport_area(Rect::new(0, 4, 40, 2));
    let lines = vec![Line::from("a\x1b[2Jb\u{202e}c\u{200b}d")];
    insert_before(&mut term, lines).unwrap();
    term.send().unwrap();

    let written = String::from_utf8_lossy(&term.backend().output);
    assert!(!written.contains("\x1b[2J"), "{written:?}");
    assert!(!written.contains('\u{202e}'), "{written:?}");
    assert!(!written.contains('\u{200b}'), "{written:?}");
    assert!(written.contains("a[2Jbcd"), "{written:?}");
}

/// What ends a write that places the cursor: moved while hidden, then
/// shown, so a write painted in pieces never shows it on the last cell.
fn placed(x: u16, y: u16) -> [CursorCall; 2] {
    [CursorCall::MoveTo(x, y), CursorCall::Show]
}

/// Whether `calls` are a write that moves the cursor (cells, clears, lines
/// printed) and places it: hidden before the first, placed after the last.
fn hidden_then_placed(calls: &[CursorCall], x: u16, y: u16) -> bool {
    calls.first() == Some(&CursorCall::Hide) && calls.ends_with(&placed(x, y))
}

/// The cursor keeps blinking at an idle prompt (§4 Cursor): a terminal
/// restarts the blink whenever the cursor is shown or moved, and the idle
/// loop redraws about once a blink period. A frame that changes nothing
/// sends nothing for the cursor; a frame that writes cells puts it back, as
/// writing moved it; a new place or a change of visibility is sent.
#[test]
fn an_unchanged_frame_sends_nothing_for_the_cursor() {
    let mut term = idle_terminal();
    // The first frame sends the viewport's clears with its cells.
    let calls = draw_with(&mut term, "> hi", Some((4, 7)));
    assert!(hidden_then_placed(&calls, 4, 7), "{calls:?}");
    let mark = term.backend().written().len();
    let writes = term.backend().writes();
    for _ in 0..3 {
        assert_eq!(draw_with(&mut term, "> hi", Some((4, 7))), []);
    }
    assert_eq!(term.backend().written().len(), mark, "nothing written");
    assert_eq!(term.backend().writes(), writes, "not even an empty write");

    // A cell changes: the cursor is put back where it was.
    let calls = draw_with(&mut term, "> ho", Some((4, 7)));
    assert!(hidden_then_placed(&calls, 4, 7), "{calls:?}");
    assert_eq!(draw_with(&mut term, "> ho", Some((4, 7))), []);

    // The cursor moves.
    assert_eq!(draw_with(&mut term, "> ho", Some((2, 7))), placed(2, 7));
    assert_eq!(draw_with(&mut term, "> ho", Some((2, 7))), []);

    // Hidden, once; shown again, placed.
    assert_eq!(draw_with(&mut term, "> ho", None), [CursorCall::Hide]);
    assert_eq!(draw_with(&mut term, "> ho", None), []);
    assert_eq!(draw_with(&mut term, "> ho", Some((2, 7))), placed(2, 7));
}

/// A frame is one write (§4 Cursor): a terminal that paints between writes
/// (Windows `ConPTY` does) would otherwise show the cursor on the cell
/// being written, or gone while it is. The cells go out hidden, the cursor
/// moved and then shown after them, all in one write; lines printed above
/// the prompt and a viewport change wait for the frame that follows and go
/// out with it; a hidden cursor is not hidden again.
#[test]
fn a_frame_is_one_write() {
    let mut term = idle_terminal();
    draw_with(&mut term, "> hi", Some((4, 7)));
    let writes = term.backend().writes();

    // A changed cell, the cursor placed.
    let calls = draw_with(&mut term, "> ho", Some((4, 7)));
    assert_eq!(term.backend().writes(), writes + 1);
    assert!(hidden_then_placed(&calls, 4, 7), "{calls:?}");
    assert_eq!(
        calls
            .iter()
            .filter(|call| **call == CursorCall::Hide)
            .count(),
        1,
        "{calls:?}"
    );

    // Lines printed above the prompt, then a frame that changes no cell.
    insert_before(&mut term, vec![Line::from("printed")]).unwrap();
    assert_eq!(term.backend().writes(), writes + 1, "nothing sent yet");
    let calls = draw_with(&mut term, "> ho", Some((4, 7)));
    assert_eq!(term.backend().writes(), writes + 2);
    assert!(hidden_then_placed(&calls, 4, 7), "{calls:?}");
    assert!(term.backend().written().contains("printed"));

    // A viewport that grew, then its first frame.
    term.set_viewport_area(Rect::new(0, 6, 40, 4));
    assert_eq!(term.backend().writes(), writes + 2, "nothing sent yet");
    let calls = draw_with(&mut term, "> ho", Some((4, 6)));
    assert_eq!(term.backend().writes(), writes + 3);
    assert!(hidden_then_placed(&calls, 4, 6), "{calls:?}");

    // Hidden already (no cursor in the frame): hidden no further.
    assert_eq!(draw_with(&mut term, "> ho", None), [CursorCall::Hide]);
    insert_before(&mut term, vec![Line::from("more")]).unwrap();
    let calls = draw_with(&mut term, "> ho", None);
    assert_eq!(term.backend().writes(), writes + 5);
    assert_eq!(calls.last(), Some(&CursorCall::Hide), "{calls:?}");
    assert_eq!(
        calls
            .iter()
            .filter(|call| **call == CursorCall::Hide)
            .count(),
        1,
        "{calls:?}"
    );
}

/// Whatever else writes to the terminal moves its cursor or may reset it
/// (scrollback printed above the prompt, a clear, the cursor's style, a
/// resize, the detail view's screen): the next frame sends the cursor
/// again, even with nothing else changed, and hides a hidden one again.
#[test]
fn a_write_outside_the_frame_sends_the_cursor_again() {
    type Writes = fn(&mut InlineTerminal<CaptureBackend>);
    let writes: [(&str, Writes); 7] = [
        ("insert_before", |term| {
            insert_before(term, vec![Line::from("printed")]).unwrap();
        }),
        ("clear", |term| term.clear().unwrap()),
        ("set_cursor_style", |term| {
            term.set_cursor_style(dark_cursor()).unwrap();
        }),
        ("clear_and_anchor_top", |term| {
            term.clear_and_anchor_top().unwrap();
        }),
        ("clear_scrollback_and_anchor_top", |term| {
            term.clear_scrollback_and_anchor_top().unwrap();
        }),
        ("reanchor_for_resize", |term| {
            let area = term.viewport_area();
            term.reanchor_for_resize(area).unwrap();
        }),
        ("the detail view's screen", |term| {
            term.show_alternate_screen().unwrap();
            term.leave_alternate_screen().unwrap();
        }),
    ];
    let prompt = |term: &InlineTerminal<CaptureBackend>| {
        let area = term.viewport_area();
        (area.x + 4, area.y)
    };
    for (name, write) in writes {
        let mut term = idle_terminal();
        let (x, y) = prompt(&term);
        draw_with(&mut term, "> hi", Some((x, y)));
        assert_eq!(draw_with(&mut term, "> hi", Some((x, y))), [], "{name}");
        write(&mut term);
        let (x, y) = prompt(&term);
        let calls = draw_with(&mut term, "> hi", Some((x, y)));
        assert!(calls.ends_with(&placed(x, y)), "{name}: {calls:?}");
        assert_eq!(draw_with(&mut term, "> hi", Some((x, y))), [], "{name}");

        draw_with(&mut term, "> hi", None);
        write(&mut term);
        let calls = draw_with(&mut term, "> hi", None);
        assert_eq!(calls.last(), Some(&CursorCall::Hide), "{name}: {calls:?}");
    }
}

/// The user's cursor is given back only when lulu set its own, and once: a
/// pipe gets neither sequence, and on a terminal a quit (`teardown`) and the
/// `Drop` after it (`reset_cursor_style`) send it one time between them.
#[test]
fn the_cursor_is_given_back_once_and_only_when_it_was_set() {
    let theme = crate::theme::Theme::default();
    let restored = cursor::restore_sequence();

    let mut piped = InlineTerminal::with_options(CaptureBackend::new(80, 30)).unwrap();
    lifecycle::start(&mut piped, &theme, false).unwrap();
    teardown(&mut piped).unwrap();
    piped.reset_cursor_style().unwrap();
    let written = piped.backend().written();
    assert!(!written.contains("\x1b[0 q"), "{written:?}");
    assert!(!written.contains("\x1b]112"), "{written:?}");

    let mut terminal = InlineTerminal::with_options(CaptureBackend::new(80, 30)).unwrap();
    lifecycle::start(&mut terminal, &theme, true).unwrap();
    teardown(&mut terminal).unwrap();
    // What `Drop` sends after a quit.
    terminal.reset_cursor_style().unwrap();
    assert_eq!(terminal.backend().written().matches(&restored).count(), 1);
}
