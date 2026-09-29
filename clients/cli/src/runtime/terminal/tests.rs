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
}

impl CaptureBackend {
    pub(crate) fn new(width: u16, height: u16) -> Self {
        Self {
            output: Vec::new(),
            size: Size { width, height },
            cursor: Position { x: 0, y: 0 },
        }
    }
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
        Ok(())
    }
    fn show_cursor(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn get_cursor_position(&mut self) -> io::Result<Position> {
        Ok(self.cursor)
    }
    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        self.cursor = position.into();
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
