use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::terminal_app::running_in_terminal_app;

/// Terminal.app adds a native prompt mark before delivering Return, Ctrl+C,
/// or Ctrl+D to a foreground application. Those marks are terminal metadata,
/// not ANSI cells, so an inline TUI must repaint the marked row before it
/// moves or scrolls the viewport.
pub(crate) fn should_repaint_prompt_mark(key: &KeyEvent) -> bool {
    terminal_app_marks_key(key, running_in_terminal_app())
}

fn terminal_app_marks_key(key: &KeyEvent, terminal_app: bool) -> bool {
    if !terminal_app {
        return false;
    }

    key.code == KeyCode::Enter
        || (matches!(key.code, KeyCode::Char('c' | 'd'))
            && key.modifiers.contains(KeyModifiers::CONTROL))
}

#[cfg(test)]
mod tests {
    use super::super::terminal_app::is_terminal_app;
    use super::*;

    #[test]
    fn apple_terminal_repaints_keys_that_create_native_marks() {
        for key in [
            KeyEvent::from(KeyCode::Enter),
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
        ] {
            assert!(terminal_app_marks_key(
                &key,
                is_terminal_app(Some("Apple_Terminal"))
            ));
        }
    }

    #[test]
    fn other_keys_and_terminals_do_not_request_the_extra_repaint() {
        assert!(!terminal_app_marks_key(
            &KeyEvent::from(KeyCode::Char('x')),
            true
        ));
        assert!(!terminal_app_marks_key(
            &KeyEvent::from(KeyCode::Enter),
            is_terminal_app(Some("iTerm.app"))
        ));
        assert!(!terminal_app_marks_key(
            &KeyEvent::from(KeyCode::Enter),
            is_terminal_app(None)
        ));
    }
}
