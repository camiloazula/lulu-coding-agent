//! Strip the characters a terminal would obey rather than draw.
//!
//! Everything the TUI shows is untrusted text: model deltas, tool results, a
//! project file echoed back through `read`. A result carrying `\x1b]0;x\x07`
//! retitles the window, `\x1b[2J` wipes the screen, a bidi override reorders
//! what the user reads, and a zero-width joiner hides a character from view.
//! Ratatui's buffer rendering happens to drop control graphemes on the way to
//! the viewport, but the scrollback path prints spans verbatim and one-shot
//! mode prints deltas straight to stdout. This module is the explicit
//! guarantee those paths share, applied where text becomes terminal or
//! clipboard output. The definition lives in `capabilities_core` so the
//! SDK and the capabilities strip the same characters.

use std::borrow::Cow;

use ratatui::text::Line;

/// The test-side predicate: tests assert a text has no hostile character left.
#[cfg(test)]
pub(crate) use agent::capabilities_core::is_hostile;
pub(crate) use agent::capabilities_core::sanitize_text;

/// A file path as a notice shows it: each terminal control character shown as
/// U+FFFD, not removed. Removing one could read as another real directory
/// (`/tmp/a<RLO>b` as `/tmp/ab`).
pub(crate) fn path_text(path: &std::path::Path) -> String {
    agent::capabilities_core::mark_hostile(&path.display().to_string()).into_owned()
}

/// [`sanitize_text`] over every span of every line, keeping styles intact.
pub(crate) fn sanitize_lines(mut lines: Vec<Line<'static>>) -> Vec<Line<'static>> {
    for line in &mut lines {
        for span in &mut line.spans {
            if let Cow::Owned(clean) = sanitize_text(&span.content) {
                span.content = Cow::Owned(clean);
            }
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::{Color, Style};
    use ratatui::text::Span;

    #[test]
    fn lines_keep_their_styles_while_losing_controls() {
        let style = Style::default().fg(Color::Red);
        let lines = sanitize_lines(vec![Line::from(vec![
            Span::raw("ok"),
            Span::styled("\x1b[2Jred", style),
        ])]);
        assert_eq!(lines[0].spans[0].content, "ok");
        assert_eq!(lines[0].spans[1].content, "[2Jred");
        assert_eq!(lines[0].spans[1].style, style);
    }
}
