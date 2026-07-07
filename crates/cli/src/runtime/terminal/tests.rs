use super::*;
use ratatui::backend::WindowSize;
use ratatui::buffer::Cell;
use ratatui::text::Line;

struct CaptureBackend {
    output: Vec<u8>,
    size: Size,
    cursor: Position,
}

impl CaptureBackend {
    fn new(width: u16, height: u16) -> Self {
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
fn terminal_app_mark_finish_is_apple_terminal_only() {
    let mut apple_terminal = Vec::new();
    write_shell_command_finished_for_terminal_app(&mut apple_terminal, Some("Apple_Terminal"))
        .unwrap();
    assert_eq!(apple_terminal, FINALTERM_COMMAND_FINISHED_OK);

    let mut ghostty = Vec::new();
    write_shell_command_finished_for_terminal_app(&mut ghostty, Some("ghostty")).unwrap();
    assert!(ghostty.is_empty());

    let mut unknown = Vec::new();
    write_shell_command_finished_for_terminal_app(&mut unknown, None).unwrap();
    assert!(unknown.is_empty());
}
