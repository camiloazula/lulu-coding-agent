use std::env;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// Terminal.app adds a native prompt mark before delivering Return, Ctrl+C,
/// or Ctrl+D to a foreground application. Those marks are terminal metadata,
/// not ANSI cells, so an inline TUI must repaint the marked row before it
/// moves or scrolls the viewport.
pub(crate) fn should_repaint_prompt_mark(key: &KeyEvent) -> bool {
    let term_program = env::var("TERM_PROGRAM").ok();
    terminal_app_marks_key(key, term_program.as_deref())
}

fn terminal_app_marks_key(key: &KeyEvent, term_program: Option<&str>) -> bool {
    if term_program != Some("Apple_Terminal") {
        return false;
    }

    key.code == KeyCode::Enter
        || (matches!(key.code, KeyCode::Char('c' | 'd'))
            && key.modifiers.contains(KeyModifiers::CONTROL))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apple_terminal_repaints_keys_that_create_native_marks() {
        for key in [
            KeyEvent::from(KeyCode::Enter),
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
        ] {
            assert!(terminal_app_marks_key(&key, Some("Apple_Terminal")));
        }
    }

    #[test]
    fn other_keys_and_terminals_do_not_request_the_extra_repaint() {
        assert!(!terminal_app_marks_key(
            &KeyEvent::from(KeyCode::Char('x')),
            Some("Apple_Terminal")
        ));
        assert!(!terminal_app_marks_key(
            &KeyEvent::from(KeyCode::Enter),
            Some("iTerm.app")
        ));
        assert!(!terminal_app_marks_key(
            &KeyEvent::from(KeyCode::Enter),
            None
        ));
    }
}
