//! Problem states (design spec §9.10) and a command's errors, in the one
//! shape §8 gives every problem: glyph and title, one line of cause, then the
//! keys that fix it.
//!
//! ```text
//!   ▲ Stopped before finishing
//!     It said "Let me read the rest:" but made no tool call.
//!     enter resume  ·  /retry start over  ·  /model try another model
//! ```

use agent::present::{Hint, Problem};
use agent::TurnIncomplete;
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};

use super::RIGHT_MARGIN;
use crate::format;
use crate::glyph::Glyph;
use crate::keymap::{hint_pair, hint_spans, Redo};
use crate::theme::theme;
use crate::turn::Failure;

/// Cause and keys rows sit under the title's words: gutter plus glyph.
const INDENT: &str = "    ";

/// A problem's keys: `enter` when it answers one, then commands
/// (`agent::present`'s, every frontend's).
struct Keys {
    redo: Option<Redo>,
    commands: &'static [Hint],
}

/// `▲ Stopped before finishing` (warn, bold), what the model left undone,
/// and the keys: `enter resume` unless the turn had already resumed one
/// (the second strike: nothing resumes it on its own any more).
pub(super) fn render_incomplete(ending: &TurnIncomplete, width: usize) -> Vec<Line<'static>> {
    let shape = Problem::incomplete(ending);
    let keys = Keys {
        redo: (!ending.recovery_spent).then_some(Redo::Resume),
        commands: shape.hints(),
    };
    problem(
        Glyph::Incomplete,
        theme().warn,
        shape.title(),
        &sentence(&ending.detail()),
        &keys,
        width,
    )
}

/// `✗ The turn failed` (err, bold), the error as its cause, and the keys:
/// `enter try again` (runs the question again; a failed run only, as the
/// input's `redo`) and `/model`.
pub(super) fn render_failed(failure: Failure, message: &str, width: usize) -> Vec<Line<'static>> {
    let shape = match failure {
        Failure::Run => Problem::Failed,
        Failure::Session => Problem::NotRun,
    };
    let keys = Keys {
        redo: (failure == Failure::Run).then_some(Redo::TryAgain),
        commands: shape.hints(),
    };
    problem(
        Glyph::Failed,
        theme().err,
        shape.title(),
        &sentence(message),
        &keys,
        width,
    )
}

/// `✗ The agent stopped unexpectedly` (err, bold), what to do, and `/exit`
/// (§9.10): the agent is gone, so nothing in this session can run again.
pub(super) fn render_agent_gone(width: usize) -> Vec<Line<'static>> {
    let keys = Keys {
        redo: None,
        commands: Problem::AgentGone.hints(),
    };
    problem(
        Glyph::Failed,
        theme().err,
        Problem::AgentGone.title(),
        "Exit and restart lulu.",
        &keys,
        width,
    )
}

/// A command that failed: `✗` and its first line as the title, any other
/// lines as the cause. No keys: the command is still in the input history.
pub(super) fn render_error(text: &str, width: usize) -> Vec<Line<'static>> {
    let title = agent::first_line(text);
    let cause: Vec<&str> = text.lines().skip(1).collect();
    let keys = Keys {
        redo: None,
        commands: &[],
    };
    problem(
        Glyph::Failed,
        theme().err,
        title,
        &sentence(&cause.join(" ")),
        &keys,
        width,
    )
}

/// `⊘ Stopped by you after 12s`, all in `hint`: a choice of yours, not a
/// failure (§5: `⊘` is `hint` when you stopped it).
pub(super) fn render_cancelled(elapsed_ms: u64) -> Vec<Line<'static>> {
    let hint = Style::default().fg(theme().hint);
    vec![Line::from(vec![
        Span::raw("  "),
        Span::styled(Glyph::Halted.marker(), hint),
        Span::styled(
            format!("Stopped by you after {}", format::duration(elapsed_ms)),
            hint,
        ),
    ])]
}

fn problem(
    glyph: Glyph,
    color: Color,
    title: &str,
    cause: &str,
    keys: &Keys,
    width: usize,
) -> Vec<Line<'static>> {
    let bold = Style::default().fg(color).add_modifier(Modifier::BOLD);
    let mut out = vec![Line::from(vec![
        Span::raw("  "),
        Span::styled(glyph.marker(), bold),
        Span::styled(title.to_string(), bold),
    ])];
    let cause = cause.split_whitespace().collect::<Vec<_>>().join(" ");
    let cause_width = width
        .saturating_sub(INDENT.len() + RIGHT_MARGIN as usize)
        .max(8);
    for piece in textwrap::wrap(&cause, cause_width)
        .into_iter()
        .filter(|piece| !piece.is_empty())
    {
        out.push(Line::from(vec![
            Span::raw(INDENT),
            Span::styled(piece.into_owned(), Style::default().fg(theme().muted)),
        ]));
    }
    let mut pairs: Vec<[Span<'static>; 3]> = keys
        .redo
        .map(|redo| hint_spans(redo.binding()))
        .into_iter()
        .collect();
    pairs.extend(
        keys.commands
            .iter()
            .map(|hint| hint_pair(hint.command.to_string(), hint.words)),
    );
    if !pairs.is_empty() {
        let mut spans = vec![Span::raw(INDENT)];
        for (at, pair) in pairs.into_iter().enumerate() {
            if at > 0 {
                spans.push(Span::styled(
                    format::HINT_SEPARATOR,
                    Style::default().fg(theme().hint),
                ));
            }
            spans.extend(pair);
        }
        out.push(Line::from(spans));
    }
    out
}

/// `text` as a sentence: its first letter upper case, a full stop at the end.
fn sentence(text: &str) -> String {
    let text = text.trim();
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out: String = first.to_uppercase().chain(chars).collect();
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

#[cfg(test)]
mod tests;
