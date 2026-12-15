use super::*;
use ratatui::{
    backend::{ClearType as RClearType, WindowSize},
    buffer::Cell,
    layout::{Position, Size},
};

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

fn test_app() -> App {
    App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        std::sync::Arc::new(agent::Config::default()),
        std::sync::Arc::new(agent::Config::default()),
        None,
        Vec::new(),
    )
}

fn test_terminal() -> InlineTerminal<CaptureBackend> {
    let mut terminal = InlineTerminal::with_options(CaptureBackend::new(80, 30))
        .expect("capture terminal should initialize");
    terminal.set_viewport_area(Rect::new(0, 0, 80, 5));
    terminal
}

fn line_text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

#[test]
fn reflow_restores_the_welcome_before_retained_transcript() {
    let mut terminal = test_terminal();
    let mut app = test_app();
    app.push_transcript_cell(TurnBlock::System {
        text: "retained transcript marker".to_string(),
    });

    assert_eq!(reflow_now(&mut terminal, &mut app).unwrap(), 80);
    terminal.send().unwrap();

    let written = String::from_utf8_lossy(&terminal.backend().output);
    let welcome_at = written
        .find(agent::present::TAGLINE)
        .expect("reflow should restore the welcome block");
    let transcript_at = written
        .find("retained transcript marker")
        .expect("reflow should restore retained transcript content");
    assert!(welcome_at < transcript_at);
}

#[test]
fn reflow_restores_the_welcome_when_transcript_is_empty() {
    let mut terminal = test_terminal();
    let mut app = test_app();

    reflow_now(&mut terminal, &mut app).unwrap();
    terminal.send().unwrap();

    let written = String::from_utf8_lossy(&terminal.backend().output);
    assert!(
        written.contains(agent::present::TAGLINE),
        "the welcome block"
    );
}

#[test]
fn user_bar_trailing_blank_separates_consecutive_prompts() {
    let first = TurnBlock::UserBar {
        text: "first prompt".to_string(),
        verb_len: None,
    };
    let second = TurnBlock::UserBar {
        text: "second prompt".to_string(),
        verb_len: None,
    };
    let mut combined = Vec::new();
    let mut last_blank = true;
    let mut last_kind = None;

    append_rendered_block(
        &mut combined,
        &mut last_blank,
        &mut last_kind,
        first.kind(),
        vec![Line::raw("first prompt")],
        block_needs_trailing_blank(&first),
    );
    append_rendered_block(
        &mut combined,
        &mut last_blank,
        &mut last_kind,
        second.kind(),
        vec![Line::raw("second prompt")],
        block_needs_trailing_blank(&second),
    );

    assert_eq!(combined.len(), 4);
    assert_eq!(line_text(&combined[0]), "first prompt");
    assert!(line_is_default_blank(&combined[1]));
    assert_eq!(line_text(&combined[2]), "second prompt");
    assert!(line_is_default_blank(&combined[3]));
}

#[test]
fn user_bar_trailing_blank_dedups_before_system_output() {
    let command = TurnBlock::UserBar {
        text: "tell me the cwd".to_string(),
        verb_len: None,
    };
    let mut combined = Vec::new();
    let mut last_blank = true;
    let mut last_kind = None;

    append_rendered_block(
        &mut combined,
        &mut last_blank,
        &mut last_kind,
        command.kind(),
        vec![Line::raw("tell me the cwd")],
        block_needs_trailing_blank(&command),
    );
    append_rendered_block(
        &mut combined,
        &mut last_blank,
        &mut last_kind,
        BlockKind::System,
        vec![Line::raw("$ pwd")],
        false,
    );

    assert_eq!(combined.len(), 3);
    assert_eq!(line_text(&combined[0]), "tell me the cwd");
    assert!(line_is_default_blank(&combined[1]));
    assert_eq!(line_text(&combined[2]), "$ pwd");
}

/// A reflow prints a loaded session as its first print did: the earlier
/// turns as one line, the work of a folded turn as its row, never the cells
/// it stands for.
#[test]
fn reflow_prints_a_loaded_session_as_it_was_first_printed() {
    let mut terminal = test_terminal();
    let mut app = test_app();
    let mut messages = Vec::new();
    for n in 1..=12 {
        messages.push(agent::model::Message::user(format!("q{n:02}")));
        messages.push(agent::model::Message::assistant_text(format!("a{n:02}")));
    }
    let saved = resume::Saved {
        messages,
        recorded: agent::turn::trace::Recorded::default(),
    };
    resume::print_saved(&mut app, &saved);
    let first: Vec<String> = pending_lines(&mut app, 80).iter().map(line_text).collect();

    reflow_now(&mut terminal, &mut app).unwrap();
    terminal.send().unwrap();
    let written = String::from_utf8_lossy(&terminal.backend().output);
    assert!(written.contains("… 2 earlier turns"), "{written}");
    assert!(
        written.contains("q12") && written.contains("q03"),
        "{written}"
    );
    assert!(
        !written.contains("q02") && !written.contains("a01"),
        "{written}"
    );
    assert!(first.iter().any(|row| row.contains("… 2 earlier turns")));
    assert!(
        pending_lines(&mut app, 80).is_empty(),
        "nothing is left to print after a reflow"
    );
}

/// A reflow after a load prints the session loaded and none of the
/// conversation left: its blocks went with the reducer, so a resize cannot
/// bring them back above the loaded turns.
#[test]
fn reflow_after_a_load_prints_none_of_the_conversation_left() {
    let mut terminal = test_terminal();
    let mut app = test_app();
    let left = resume::Saved {
        messages: vec![
            agent::model::Message::user("left behind?"),
            agent::model::Message::assistant_text("Gone."),
        ],
        recorded: agent::turn::trace::Recorded::default(),
    };
    resume::print_saved(&mut app, &left);
    let printed: Vec<String> = pending_lines(&mut app, 80).iter().map(line_text).collect();
    assert!(printed.iter().any(|row| row.contains("left behind?")));

    app.forget_conversation();
    let loaded = resume::Saved {
        messages: vec![
            agent::model::Message::user("loaded?"),
            agent::model::Message::assistant_text("Here."),
        ],
        recorded: agent::turn::trace::Recorded::default(),
    };
    resume::print_saved(&mut app, &loaded);
    let _ = pending_lines(&mut app, 80);

    reflow_now(&mut terminal, &mut app).unwrap();
    terminal.send().unwrap();
    let written = String::from_utf8_lossy(&terminal.backend().output);
    assert!(
        written.contains("loaded?") && written.contains("Here."),
        "{written}"
    );
    assert!(
        !written.contains("left behind") && !written.contains("Gone."),
        "{written}"
    );
}
