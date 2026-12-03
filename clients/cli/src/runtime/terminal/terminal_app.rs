//! macOS Terminal.app, told apart by `TERM_PROGRAM`: it draws block
//! characters from the font, shorter than its rows, and adds native prompt
//! marks (see `prompt_marks`).

use std::env;

/// The `TERM_PROGRAM` Terminal.app sets.
const TERM_PROGRAM: &str = "Apple_Terminal";

/// Whether `term_program` (the value of `TERM_PROGRAM`, if set) names
/// Terminal.app.
pub(crate) fn is_terminal_app(term_program: Option<&str>) -> bool {
    term_program == Some(TERM_PROGRAM)
}

/// Whether lulu runs in Terminal.app.
pub(crate) fn running_in_terminal_app() -> bool {
    is_terminal_app(env::var("TERM_PROGRAM").ok().as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_apple_terminal_is_terminal_app() {
        assert!(is_terminal_app(Some("Apple_Terminal")));
        for other in [
            "iTerm.app",
            "ghostty",
            "WezTerm",
            "vscode",
            "apple_terminal",
            "",
        ] {
            assert!(!is_terminal_app(Some(other)), "{other}");
        }
        assert!(!is_terminal_app(None));
    }
}
