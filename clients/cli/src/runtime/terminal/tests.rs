#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use ratatui::backend::WindowSize;
use ratatui::buffer::Cell;
use ratatui::text::Line;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use agent::turn::Stop;

/// A backend with a screen size that keeps what is written to it and draws
/// nothing: enough to drive the viewport's bookkeeping in tests.
pub(crate) struct CaptureBackend {
    output: Vec<u8>,
    size: Size,
    cursor: Position,
    /// How much of `output` the last `take_cursor_calls` took.
    taken: usize,
    /// How many writes `output` arrived in.
    writes: usize,
    /// Where every write is also copied, to read what a dropped terminal wrote.
    sink: Option<Rc<RefCell<Vec<u8>>>>,
}

/// One cursor command written to a [`CaptureBackend`], read off its bytes:
/// `MoveTo` is every CUP, the cells' included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CursorCall {
    Hide,
    Show,
    MoveTo(u16, u16),
}

/// The cursor commands in `bytes`, in order: DECTCEM reset and set, and
/// every CUP (`CSI row ; col H`) as a zero-based `MoveTo`.
fn cursor_calls_in(bytes: &[u8]) -> Vec<CursorCall> {
    let mut calls = Vec::new();
    let mut rest = bytes;
    while let Some(at) = rest.iter().position(|&b| b == 0x1b) {
        rest = &rest[at + 1..];
        if rest.starts_with(b"[?25l") {
            calls.push(CursorCall::Hide);
        } else if rest.starts_with(b"[?25h") {
            calls.push(CursorCall::Show);
        } else if let Some(cup) = rest.strip_prefix(b"[") {
            let end = cup
                .iter()
                .position(|b| !b.is_ascii_digit() && *b != b';')
                .unwrap_or(cup.len());
            if cup.get(end) == Some(&b'H') {
                let body = std::str::from_utf8(&cup[..end]).unwrap_or_default();
                if let Some((row, col)) = body.split_once(';') {
                    if let (Ok(row), Ok(col)) = (row.parse::<u16>(), col.parse::<u16>()) {
                        calls.push(CursorCall::MoveTo(col - 1, row - 1));
                    }
                }
            }
        }
    }
    calls
}

impl CaptureBackend {
    pub(crate) fn new(width: u16, height: u16) -> Self {
        Self {
            output: Vec::new(),
            size: Size { width, height },
            cursor: Position { x: 0, y: 0 },
            taken: 0,
            writes: 0,
            sink: None,
        }
    }

    /// Copy every write to `sink`, which outlives the backend.
    pub(crate) fn with_sink(mut self, sink: Rc<RefCell<Vec<u8>>>) -> Self {
        self.sink = Some(sink);
        self
    }

    /// The cursor commands written since the last call.
    pub(crate) fn take_cursor_calls(&mut self) -> Vec<CursorCall> {
        let calls = self.cursor_calls();
        self.taken = self.output.len();
        calls
    }

    /// The cursor commands written so far (or since the last take).
    pub(crate) fn cursor_calls(&self) -> Vec<CursorCall> {
        cursor_calls_in(&self.output[self.taken..])
    }

    /// How many writes everything arrived in.
    pub(crate) fn writes(&self) -> usize {
        self.writes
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
        if let Some(sink) = &self.sink {
            sink.borrow_mut().extend_from_slice(buf);
        }
        self.writes += 1;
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
    // The cursor is driven through `Write`, never through these.
    fn hide_cursor(&mut self) -> io::Result<()> {
        unreachable!("the terminal writes the cursor's commands itself")
    }
    fn show_cursor(&mut self) -> io::Result<()> {
        unreachable!("the terminal writes the cursor's commands itself")
    }
    fn get_cursor_position(&mut self) -> io::Result<Position> {
        Ok(self.cursor)
    }
    fn set_cursor_position<P: Into<Position>>(&mut self, _position: P) -> io::Result<()> {
        unreachable!("the terminal writes the cursor's commands itself")
    }
    fn clear(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn clear_region(&mut self, _clear_type: ratatui::backend::ClearType) -> io::Result<()> {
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

    let mut term = Terminal::with_options(CaptureBackend::new(80, 10)).unwrap();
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
    let mut term = Terminal::with_options(CaptureBackend::new(40, 6)).unwrap();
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

/// Draw `text` on the viewport's first row with the cursor at `cursor`
/// (hidden for `None`): the cursor commands that frame sent, with whatever
/// was queued for it. Read off the backend itself: `backend_mut` counts as
/// a write and would send it again.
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
        calls.iter().filter(|c| **c == CursorCall::Hide).count(),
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
        calls.iter().filter(|c| **c == CursorCall::Hide).count(),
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

const BAR_OFF: &str = "\x1b]9;4;0;\x1b\\";
const BAR_WORKING: &str = "\x1b]9;4;3;\x1b\\";
const BAR_WAITING: &str = "\x1b]9;4;4;100\x1b\\";

/// A flag of a test's own for "a bar may be showing", in place of the process's:
/// tests that read it never race each other, and none writes the static.
pub(crate) fn own_progress_flag() -> &'static AtomicBool {
    Box::leak(Box::new(AtomicBool::new(false)))
}

/// A prompt at the bottom of the screen on a terminal known to draw the bar.
fn bar_terminal() -> Terminal<CaptureBackend> {
    let mut term = idle_terminal().with_progress_flag(own_progress_flag());
    term.enable_progress_bar();
    term
}

/// The bar rides the frame: a state reported before a draw leaves in the
/// same write, and sends nothing for the cursor, so a keep-alive every
/// second never restarts its blink.
#[test]
fn the_progress_bar_leaves_with_the_frame_and_leaves_the_cursor_alone() {
    let mut term = bar_terminal();
    draw_with(&mut term, "> hi", Some((2, 7)));
    let idle = draw_with(&mut term, "> hi", Some((2, 7)));
    assert!(idle.is_empty(), "{idle:?}");

    let start = Instant::now();
    let writes = term.backend().writes();
    term.report_activity(Activity::Working, start);
    let calls = draw_with(&mut term, "> hi", Some((2, 7)));
    assert!(calls.is_empty(), "the cursor was not touched: {calls:?}");
    assert_eq!(term.backend().writes(), writes + 1, "one write");
    assert!(term.backend().written().ends_with(BAR_WORKING));

    // Nothing again until the keep-alive, then the same bytes, and still
    // nothing for the cursor.
    let written = term.backend().written().len();
    term.report_activity(Activity::Working, start + Duration::from_millis(500));
    assert!(draw_with(&mut term, "> hi", Some((2, 7))).is_empty());
    assert_eq!(term.backend().written().len(), written);
    term.report_activity(Activity::Working, start + progress_bar::KEEP_ALIVE);
    assert!(draw_with(&mut term, "> hi", Some((2, 7))).is_empty());
    assert_eq!(term.backend().written()[written..], *BAR_WORKING);
}

/// The states the bar shows, in the bytes a terminal reads.
#[test]
fn the_progress_bar_shows_what_the_conversation_does() {
    let mut term = bar_terminal();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    term.report_activity(Activity::Working, at(0));
    term.report_activity(Activity::Waiting, at(10));
    term.report_activity(Activity::Stopped(Stop::Failed), at(20));
    term.report_activity(Activity::Idle, at(30));
    term.draw(|_| {}).unwrap();
    let written = term.backend().written();
    assert!(
        written.contains(&format!(
            "{BAR_WORKING}{BAR_WAITING}\x1b]9;4;2;100\x1b\\{BAR_OFF}"
        )),
        "{written:?}"
    );
}

/// A terminal not known to draw the bar, and a pipe, are sent nothing.
#[test]
fn an_unsupported_terminal_is_sent_no_progress_bar() {
    let mut term = idle_terminal();
    let start = Instant::now();
    term.report_activity(Activity::Working, start);
    term.report_activity(Activity::Working, start + Duration::from_secs(5));
    term.report_activity(Activity::Waiting, start + Duration::from_secs(6));
    draw_with(&mut term, "> hi", Some((2, 7)));
    teardown(&mut term).unwrap();
    term.clear_progress_bar().unwrap();
    assert!(!term.backend().written().contains("\x1b]9;4"));
}

/// A quit (`teardown`) takes the bar down exactly once: what a `Drop` after
/// it does adds nothing, and a terminal that never showed one sends nothing.
#[test]
fn a_quit_takes_the_progress_bar_down_once_and_only_when_it_was_up() {
    let mut term = bar_terminal();
    term.report_activity(Activity::Working, Instant::now());
    draw_with(&mut term, "> hi", Some((2, 7)));
    let mark = term.backend().written().len();
    teardown(&mut term).unwrap();
    let after = term.backend().written()[mark..].to_string();
    assert_eq!(after.matches(BAR_OFF).count(), 1, "{after:?}");

    // What `Drop` does after a quit: nothing more.
    let mark = term.backend().written().len();
    term.clear_progress_bar().unwrap();
    assert_eq!(term.backend().written().len(), mark);

    let mut never = bar_terminal();
    draw_with(&mut never, "> hi", Some((2, 7)));
    teardown(&mut never).unwrap();
    never.clear_progress_bar().unwrap();
    assert!(!never.backend().written().contains("\x1b]9;4"));
}

/// A terminal dropped with a bar up (a way out that never reached
/// `teardown`) takes the bar down, once; dropped with none, it sends none.
#[test]
fn dropping_a_terminal_takes_its_progress_bar_down() {
    let sink = Rc::new(RefCell::new(Vec::new()));
    let mut term = Terminal::with_options(CaptureBackend::new(40, 10).with_sink(sink.clone()))
        .unwrap()
        .with_progress_flag(own_progress_flag());
    term.set_viewport_area(Rect::new(0, 7, 40, 3));
    term.enable_progress_bar();
    term.report_activity(Activity::Working, Instant::now());
    draw_with(&mut term, "> hi", Some((2, 7)));
    let mark = sink.borrow().len();
    drop(term);
    let after = String::from_utf8_lossy(&sink.borrow()[mark..]).into_owned();
    assert_eq!(after.matches(BAR_OFF).count(), 1, "{after:?}");

    let sink = Rc::new(RefCell::new(Vec::new()));
    let mut never = Terminal::with_options(CaptureBackend::new(40, 10).with_sink(sink.clone()))
        .unwrap()
        .with_progress_flag(own_progress_flag());
    never.enable_progress_bar();
    drop(never);
    assert!(!String::from_utf8_lossy(&sink.borrow()).contains("\x1b]9;4"));
}

/// What the ways out that hold no `Terminal` read: the flag is up while a bar
/// may be showing and down once it is taken down.
#[test]
fn the_flag_follows_the_progress_bar() {
    let flag = own_progress_flag();
    let mut term = idle_terminal().with_progress_flag(flag);
    term.enable_progress_bar();
    let start = Instant::now();
    assert!(!flag.load(Ordering::Relaxed));

    term.report_activity(Activity::Working, start);
    assert!(flag.load(Ordering::Relaxed), "a bar was queued");
    term.report_activity(Activity::Idle, start + Duration::from_millis(10));
    assert!(!flag.load(Ordering::Relaxed), "taken down by Off");

    term.report_activity(Activity::Waiting, start + Duration::from_millis(20));
    assert!(flag.load(Ordering::Relaxed));
    term.clear_progress_bar().unwrap();
    assert!(!flag.load(Ordering::Relaxed), "taken down by the way out");
}

/// The signal path and the panic hook have no `Terminal`: they take the bar
/// down when the flag says one may be showing, once, and send nothing
/// otherwise.
#[test]
fn the_handle_free_restore_takes_the_progress_bar_down_once() {
    let flag = own_progress_flag();
    let mut term = idle_terminal().with_progress_flag(flag);
    term.enable_progress_bar();
    term.report_activity(Activity::Working, Instant::now());
    assert!(flag.load(Ordering::Relaxed));

    let mut first = Vec::new();
    lifecycle::restore_from(&mut first, false, flag).unwrap();
    assert!(String::from_utf8_lossy(&first).contains(BAR_OFF));
    assert!(!flag.load(Ordering::Relaxed), "taken");

    let mut second = Vec::new();
    lifecycle::restore_from(&mut second, false, flag).unwrap();
    assert!(!String::from_utf8_lossy(&second).contains("\x1b]9;4"));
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
