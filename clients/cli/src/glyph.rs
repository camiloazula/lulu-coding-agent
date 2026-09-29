//! The glyph vocabulary: every symbol the TUI uses as a status marker, each
//! with exactly one meaning (design spec §5). Renderers name a [`Glyph`];
//! nothing else writes these symbols as literals, and a test fails if
//! anything does. Colour always comes with a glyph or a word, never alone.

use std::fmt;

use ratatui::style::Style;
use ratatui::text::Span;

use crate::theme::{theme, Token};

/// A status symbol and the one thing it means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Glyph {
    /// `❯` The input prompt.
    Prompt,
    /// `▌` Your message, on every line of it.
    YourMessage,
    /// `◇` The model's reasoning.
    Reasoning,
    /// `✓` A step done.
    Done,
    /// `⠋` A step or turn running: the braille spinner (see [`SPINNER`]).
    Running,
    /// `✗` Failed; always followed by a cause.
    Failed,
    /// `⊘` A question waiting on you, or a turn stopped by you.
    Halted,
    /// `▲` A turn that stopped before finishing.
    Incomplete,
    /// `↻` A draft rejected and retried.
    Retried,
    /// `→` A notice from Lulu.
    Notice,
    /// `›` The focused row in any list.
    Focus,
    /// `●` Choose-one lists: the chosen option. The status line's mode dot
    /// is the chosen permission mode, in that mode's colour.
    Chosen,
    /// `○` Choose-one lists: the other options.
    Unchosen,
    /// `▸` Folded.
    Folded,
    /// `▾` Unfolded.
    Unfolded,
    /// `└` A step's output.
    Output,
    /// `▰` A context meter cell, filled or empty.
    Meter,
}

/// The spinner's frames, in order; the first is [`Glyph::Running`].
pub(crate) const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

impl Glyph {
    #[cfg(test)]
    pub(crate) const ALL: [Glyph; 17] = [
        Glyph::Prompt,
        Glyph::YourMessage,
        Glyph::Reasoning,
        Glyph::Done,
        Glyph::Running,
        Glyph::Failed,
        Glyph::Halted,
        Glyph::Incomplete,
        Glyph::Retried,
        Glyph::Notice,
        Glyph::Focus,
        Glyph::Chosen,
        Glyph::Unchosen,
        Glyph::Folded,
        Glyph::Unfolded,
        Glyph::Output,
        Glyph::Meter,
    ];

    /// The symbol, one terminal cell wide.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Glyph::Prompt => "❯",
            Glyph::YourMessage => "▌",
            Glyph::Reasoning => "◇",
            Glyph::Done => "✓",
            Glyph::Running => SPINNER[0],
            Glyph::Failed => "✗",
            Glyph::Halted => "⊘",
            Glyph::Incomplete => "▲",
            Glyph::Retried => "↻",
            Glyph::Notice => "→",
            Glyph::Focus => "›",
            Glyph::Chosen => "●",
            Glyph::Unchosen => "○",
            Glyph::Folded => "▸",
            Glyph::Unfolded => "▾",
            Glyph::Output => "└",
            Glyph::Meter => "▰",
        }
    }

    /// The symbol and one space: the prefix a row starts with.
    pub(crate) const fn marker(self) -> &'static str {
        match self {
            Glyph::Prompt => "❯ ",
            Glyph::YourMessage => "▌ ",
            Glyph::Reasoning => "◇ ",
            Glyph::Done => "✓ ",
            Glyph::Running => "⠋ ",
            Glyph::Failed => "✗ ",
            Glyph::Halted => "⊘ ",
            Glyph::Incomplete => "▲ ",
            Glyph::Retried => "↻ ",
            Glyph::Notice => "→ ",
            Glyph::Focus => "› ",
            Glyph::Chosen => "● ",
            Glyph::Unchosen => "○ ",
            Glyph::Folded => "▸ ",
            Glyph::Unfolded => "▾ ",
            Glyph::Output => "└ ",
            Glyph::Meter => "▰ ",
        }
    }

    /// The colour the glyph is drawn in (spec §5). `⊘` is `hint` when you
    /// stopped the turn, an empty meter cell is `line`, a meter at 80% is
    /// `warn`, and the mode dot takes its mode's colour (§9.3): those
    /// callers pick the colour themselves.
    pub(crate) const fn token(self) -> Token {
        match self {
            Glyph::Prompt
            | Glyph::YourMessage
            | Glyph::Running
            | Glyph::Focus
            | Glyph::Chosen
            | Glyph::Meter => Token::Accent,
            Glyph::Done => Token::Ok,
            Glyph::Failed => Token::Err,
            Glyph::Halted | Glyph::Incomplete => Token::Warn,
            Glyph::Notice => Token::Muted,
            Glyph::Reasoning
            | Glyph::Retried
            | Glyph::Unchosen
            | Glyph::Folded
            | Glyph::Unfolded
            | Glyph::Output => Token::Hint,
        }
    }

    /// The row prefix ([`Glyph::marker`]) in the glyph's colour.
    pub(crate) fn span(self) -> Span<'static> {
        Span::styled(
            self.marker(),
            Style::default().fg(theme().get(self.token())),
        )
    }

    /// `▾` when `expanded`, else `▸`.
    pub(crate) const fn fold(expanded: bool) -> Glyph {
        if expanded {
            Glyph::Unfolded
        } else {
            Glyph::Folded
        }
    }

    /// `●` for the chosen option of a choose-one list, else `○`.
    pub(crate) const fn choice(chosen: bool) -> Glyph {
        if chosen {
            Glyph::Chosen
        } else {
            Glyph::Unchosen
        }
    }

    /// The spinner frame for animation step `phase`.
    pub(crate) const fn spinner(phase: usize) -> &'static str {
        SPINNER[phase % SPINNER.len()]
    }
}

impl fmt::Display for Glyph {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
pub(crate) mod tests;
