#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use ratatui::backend::WindowSize;
use ratatui::buffer::Cell;
use ratatui::text::Line;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use agent::turn::TurnStop;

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

/// Draw `text` on the viewport's first row with the cursor at `cursor`
/// (hidden for `None`): the cursor commands that frame sent, with whatever
/// was queued for it. Read off the backend itself: `backend_mut` counts as
/// a write and would send it again.
fn draw_with(
    term: &mut InlineTerminal<CaptureBackend>,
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
fn idle_terminal() -> InlineTerminal<CaptureBackend> {
    let mut term = InlineTerminal::with_options(CaptureBackend::new(40, 10)).unwrap();
    term.set_viewport_area(Rect::new(0, 7, 40, 3));
    term
}

/// A flag of a test's own for "a bar may be showing", in place of the process's:
/// tests that read it never race each other, and none writes the static.
pub(crate) fn own_progress_flag() -> &'static AtomicBool {
    Box::leak(Box::new(AtomicBool::new(false)))
}

mod restore;
mod screen;
