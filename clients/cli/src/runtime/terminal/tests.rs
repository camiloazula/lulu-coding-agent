use super::*;
use ratatui::backend::WindowSize;
use ratatui::buffer::Cell;
use ratatui::text::Line;

/// A backend with a screen size that keeps what is written to it and draws
/// nothing: enough to drive the viewport's bookkeeping in tests.
pub(crate) struct CaptureBackend {
    output: Vec<u8>,
    size: Size,
    cursor: Position,
    /// The cursor commands sent, in order: they write nothing to `output`.
    cursor_calls: Vec<CursorCall>,
}

/// One cursor command a [`CaptureBackend`] was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CursorCall {
    Hide,
    Show,
    MoveTo(u16, u16),
}

impl CaptureBackend {
    pub(crate) fn new(width: u16, height: u16) -> Self {
        Self {
            output: Vec::new(),
            size: Size { width, height },
            cursor: Position { x: 0, y: 0 },
            cursor_calls: Vec::new(),
        }
    }

    /// The cursor commands sent since the last call.
    pub(crate) fn take_cursor_calls(&mut self) -> Vec<CursorCall> {
        std::mem::take(&mut self.cursor_calls)
    }

    /// The cursor commands sent so far (or since the last take).
    pub(crate) fn cursor_calls(&self) -> &[CursorCall] {
        &self.cursor_calls
    }

    /// Everything written so far, escapes included.
    pub(crate) fn written(&self) -> String {
        String::from_utf8_lossy(&self.output).into_owned()
    }

    /// The screen changes size, as a terminal window resized.
    pub(crate) fn resize(&mut self, width: u16, height: u16) {
        self.size = Size { width, height };
    }
}

/// The detail view's screen (§9.15): the alternate screen, all of it the
/// viewport; leaving it puts the inline viewport back where it was, its
/// rows cleared for a whole repaint.
#[test]
fn the_alternate_screen_keeps_the_inline_viewport() {
    let mut term = Terminal::with_options(CaptureBackend::new(80, 30)).unwrap();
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
        Terminal::clear_and_anchor_top,
        Terminal::clear_scrollback_and_anchor_top,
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
    use crate::theme::{Depth, Mode, Theme};
    cursor::set_sequence(&Theme::new(
        Mode::Dark,
        Depth::TrueColor,
        agent::config::DiffPalette::Standard,
    ))
}

/// Setup gives a terminal lulu's cursor, a blinking accent block, with the
/// first viewport; a stdout that is no terminal keeps its own.
#[test]
fn the_setup_path_sets_the_cursor_on_a_terminal_only() {
    let theme = crate::theme::Theme::default();
    let mut term = Terminal::with_options(CaptureBackend::new(80, 30)).unwrap();
    lifecycle::start(&mut term, &theme, true).unwrap();
    let written = term.backend().written();
    assert!(
        written.starts_with("\x1b[1 q\x1b]12;#FF7033\x07"),
        "{written:?}"
    );
    assert_eq!(term.viewport_area(), Rect::new(0, 0, 80, 5));

    let mut term = Terminal::with_options(CaptureBackend::new(80, 30)).unwrap();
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
        let mut term = Terminal::with_options(CaptureBackend::new(80, 30)).unwrap();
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
    let mut term = Terminal::with_options(CaptureBackend::new(80, 30)).unwrap();
    term.set_cursor_style(set.clone()).unwrap();
    assert_eq!(term.backend().written(), set);

    term.show_alternate_screen().unwrap();
    let entered = format!("\x1b[?1049h{set}");
    assert!(term.backend().written().contains(&entered));

    term.leave_alternate_screen().unwrap();
    let left = format!("\x1b[?1049l{set}");
    assert!(term.backend().written().contains(&left));
}

impl Write for CaptureBackend {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.output.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Backend for CaptureBackend {
    type Error = io::Error;
    fn draw<'a, I>(&mut self, _content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        Ok(())
    }
    fn append_lines(&mut self, _line_count: u16) -> io::Result<()> {
        Ok(())
    }
    fn hide_cursor(&mut self) -> io::Result<()> {
        self.cursor_calls.push(CursorCall::Hide);
        Ok(())
    }
    fn show_cursor(&mut self) -> io::Result<()> {
        self.cursor_calls.push(CursorCall::Show);
        Ok(())
    }
    fn get_cursor_position(&mut self) -> io::Result<Position> {
        Ok(self.cursor)
    }
    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        self.cursor = position.into();
        self.cursor_calls
            .push(CursorCall::MoveTo(self.cursor.x, self.cursor.y));
        Ok(())
    }
    fn clear(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn clear_region(&mut self, _clear_type: RClearType) -> io::Result<()> {
        Ok(())
    }
    fn size(&self) -> io::Result<Size> {
        Ok(self.size)
    }
    fn window_size(&mut self) -> io::Result<WindowSize> {
        Ok(WindowSize {
            columns_rows: self.size,
            pixels: self.size,
        })
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn set_viewport_area_resizes_both_buffers() {
    let mut term = Terminal::with_options(CaptureBackend::new(20, 10)).unwrap();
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
    let mut term = Terminal::with_options(CaptureBackend::new(20, 10)).unwrap();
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
    let mut term = Terminal::with_options(CaptureBackend::new(20, 6)).unwrap();
    term.set_viewport_area(Rect::new(0, 0, 20, 2));
    let lines: Vec<Line<'static>> = (0..10).map(|i| Line::from(format!("L{i:02}"))).collect();
    insert_before(&mut term, lines).unwrap();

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
        elapsed_ms: Some(12),
    };

    let mut term = Terminal::with_options(CaptureBackend::new(80, 10)).unwrap();
    term.set_viewport_area(Rect::new(0, 7, 80, 3));
    insert_before(&mut term, block_to_lines(&block, 80)).unwrap();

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
    let mut term = Terminal::with_options(CaptureBackend::new(40, 6)).unwrap();
    term.set_viewport_area(Rect::new(0, 4, 40, 2));
    let lines = vec![Line::from("a\x1b[2Jb\u{202e}c\u{200b}d")];
    insert_before(&mut term, lines).unwrap();

    let written = String::from_utf8_lossy(&term.backend().output);
    assert!(!written.contains("\x1b[2J"), "{written:?}");
    assert!(!written.contains('\u{202e}'), "{written:?}");
    assert!(!written.contains('\u{200b}'), "{written:?}");
    assert!(written.contains("a[2Jbcd"), "{written:?}");
}

/// Draw `text` on the viewport's first row with the cursor at `cursor`
/// (hidden for `None`): the cursor commands that frame sent. Read off the
/// backend itself: `backend_mut` counts as a write and would send it again.
fn draw_with(
    term: &mut Terminal<CaptureBackend>,
    text: &str,
    cursor: Option<(u16, u16)>,
) -> Vec<CursorCall> {
    term.backend.take_cursor_calls();
    term.draw(|frame| {
        let area = frame.area();
        frame.render_widget(Line::from(text.to_string()), area);
        if let Some(position) = cursor {
            frame.set_cursor_position(position);
        }
    })
    .unwrap();
    term.backend.take_cursor_calls()
}

/// A prompt at the bottom of the screen, as lulu sits idle.
fn idle_terminal() -> Terminal<CaptureBackend> {
    let mut term = Terminal::with_options(CaptureBackend::new(40, 10)).unwrap();
    term.set_viewport_area(Rect::new(0, 7, 40, 3));
    term
}

fn placed(x: u16, y: u16) -> [CursorCall; 2] {
    [CursorCall::Show, CursorCall::MoveTo(x, y)]
}

/// The cursor keeps blinking at an idle prompt (§4 Cursor): a terminal
/// restarts the blink whenever the cursor is shown or moved, and the idle
/// loop redraws about once a blink period. A frame that changes nothing
/// sends nothing for the cursor; a frame that writes cells puts it back, as
/// writing moved it; a new place or a change of visibility is sent.
#[test]
fn an_unchanged_frame_sends_nothing_for_the_cursor() {
    let mut term = idle_terminal();
    assert_eq!(draw_with(&mut term, "> hi", Some((4, 7))), placed(4, 7));
    let mark = term.backend().written().len();
    for _ in 0..3 {
        assert_eq!(draw_with(&mut term, "> hi", Some((4, 7))), []);
    }
    assert_eq!(term.backend().written().len(), mark, "nothing written");

    // A cell changes: the cursor is put back where it was.
    assert_eq!(draw_with(&mut term, "> ho", Some((4, 7))), placed(4, 7));
    assert_eq!(draw_with(&mut term, "> ho", Some((4, 7))), []);

    // The cursor moves.
    assert_eq!(draw_with(&mut term, "> ho", Some((2, 7))), placed(2, 7));
    assert_eq!(draw_with(&mut term, "> ho", Some((2, 7))), []);

    // Hidden, once; shown again, placed.
    assert_eq!(draw_with(&mut term, "> ho", None), [CursorCall::Hide]);
    assert_eq!(draw_with(&mut term, "> ho", None), []);
    assert_eq!(draw_with(&mut term, "> ho", Some((2, 7))), placed(2, 7));
}

/// Whatever else writes to the terminal moves its cursor or may reset it
/// (scrollback printed above the prompt, a clear, the cursor's style, a
/// resize, the detail view's screen): the next frame sends the cursor
/// again, even with nothing else changed, and hides a hidden one again.
#[test]
fn a_write_outside_the_frame_sends_the_cursor_again() {
    type Writes = fn(&mut Terminal<CaptureBackend>);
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
    let prompt = |term: &Terminal<CaptureBackend>| {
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
        assert_eq!(calls.last(), Some(&CursorCall::MoveTo(x, y)), "{name}");
        assert_eq!(draw_with(&mut term, "> hi", Some((x, y))), [], "{name}");

        draw_with(&mut term, "> hi", None);
        write(&mut term);
        let calls = draw_with(&mut term, "> hi", None);
        assert_eq!(calls, [CursorCall::Hide], "{name}");
    }
}

/// The user's cursor is given back only when lulu set its own, and once: a
/// pipe gets neither sequence, and on a terminal a quit (`teardown`) and the
/// `Drop` after it (`reset_cursor_style`) send it one time between them.
#[test]
fn the_cursor_is_given_back_once_and_only_when_it_was_set() {
    let theme = crate::theme::Theme::default();
    let restored = cursor::restore_sequence();

    let mut piped = Terminal::with_options(CaptureBackend::new(80, 30)).unwrap();
    lifecycle::start(&mut piped, &theme, false).unwrap();
    teardown(&mut piped).unwrap();
    piped.reset_cursor_style().unwrap();
    let written = piped.backend().written();
    assert!(!written.contains("\x1b[0 q"), "{written:?}");
    assert!(!written.contains("\x1b]112"), "{written:?}");

    let mut terminal = Terminal::with_options(CaptureBackend::new(80, 30)).unwrap();
    lifecycle::start(&mut terminal, &theme, true).unwrap();
    teardown(&mut terminal).unwrap();
    // What `Drop` sends after a quit.
    terminal.reset_cursor_style().unwrap();
    assert_eq!(terminal.backend().written().matches(&restored).count(), 1);
}

/// The threads the panic hook under test restored the terminal for.
static RESTORED_FOR: std::sync::Mutex<Vec<std::thread::ThreadId>> =
    std::sync::Mutex::new(Vec::new());

/// The panic hook is the process's: a test that swaps it holds this for as long
/// as it does, so no two swaps overlap and lose each other's panics.
static HOOK_IN_USE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Run `body` with [`lifecycle::panic_hook`] installed (recording the threads it
/// restored the terminal for, forwarding every panic to the hook in place).
fn with_the_panic_hook(body: impl FnOnce()) {
    let _held = HOOK_IN_USE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    hooked(body);
}

/// [`with_the_panic_hook`] for a caller that holds [`HOOK_IN_USE`] already.
fn hooked(body: impl FnOnce()) {
    let original: std::sync::Arc<lifecycle::PanicHook> =
        std::sync::Arc::new(std::panic::take_hook());
    let forward = std::sync::Arc::clone(&original);
    std::panic::set_hook(lifecycle::panic_hook(
        || {
            RESTORED_FOR
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(std::thread::current().id());
        },
        Box::new(move |info| forward(info)),
    ));
    // The hook goes back whatever `body` does, a failed assertion included (the
    // next test would otherwise run under this one's), and the failure goes on.
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
    std::panic::set_hook(Box::new(move |info| original(info)));
    if let Err(failure) = outcome {
        std::panic::resume_unwind(failure);
    }
}

/// How many times the hook restored the terminal for this thread.
fn restores_here() -> usize {
    let me = std::thread::current().id();
    RESTORED_FOR
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .filter(|id| **id == me)
        .count()
}

/// A panic nothing catches puts the terminal back; one a `catch_unwind`
/// handles (a keyring that blows up) leaves raw mode on, as the program goes on.
#[test]
fn the_panic_hook_restores_the_terminal_only_for_a_panic_nobody_catches() {
    with_the_panic_hook(|| {
        let handled = agent::panics::catch(|| panic!("a keyring that panics"));
        assert!(handled.is_err());
        assert_eq!(
            restores_here(),
            0,
            "a handled panic leaves the terminal alone"
        );
        let unhandled = std::panic::catch_unwind(|| panic!("a bug nothing catches"));
        assert!(unhandled.is_err());
        assert_eq!(restores_here(), 1, "an unhandled one restores it");
    });
}

/// A handled panic that turns fatal (a destructor panics while it unwinds, which
/// aborts the process once the hook has run) is not left without a trace: the
/// second hook call restores the terminal and runs the previous hook.
#[test]
fn a_second_panic_in_the_unwind_of_a_handled_one_restores_the_terminal() {
    struct Second;
    impl Drop for Second {
        fn drop(&mut self) {
            // Caught by a plain catch: the hook still runs for it.
            let _ = std::panic::catch_unwind(|| panic!("a destructor that panics"));
        }
    }
    with_the_panic_hook(|| {
        let handled = agent::panics::catch(|| {
            let _second = Second;
            panic!("the first panic, handled");
        });
        assert!(handled.is_err());
        assert_eq!(
            restores_here(),
            1,
            "the second call restored, the first did not"
        );
    });
}

/// A body that fails an assertion still gives the hook back: the test after it
/// does not run under this one's.
#[test]
fn the_panic_hook_is_put_back_when_the_body_fails() {
    let _held = HOOK_IN_USE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let failed = std::panic::catch_unwind(|| hooked(|| panic!("a failing assertion")));
    assert!(failed.is_err(), "the failure goes on");
    let before = restores_here();
    let after = std::panic::catch_unwind(|| panic!("a panic under the hook put back"));
    assert!(after.is_err());
    assert_eq!(
        restores_here(),
        before,
        "this test's hook is no longer in place"
    );
}
