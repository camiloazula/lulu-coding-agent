//! The glyph vocabulary: every symbol the TUI uses as a status marker, each
//! with exactly one meaning (design spec §5). Renderers name a [`Glyph`];
//! nothing else writes these symbols as literals, and a test fails if
//! anything does. Colour always comes with a glyph or a word, never alone.
//! The mode glyphs (§9.3) reuse two symbols, each always beside its word:
//! `●` is also the chosen option, and `▲` (attention) also a turn that
//! stopped before finishing.

use std::fmt;

use capability_permission::Mode;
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
    /// `●` Choose-one lists: the chosen option.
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
    /// `●` The permission mode `default`, always followed by its word.
    ModeDefault,
    /// `◆` The permission mode `auto`, always followed by its word.
    ModeAuto,
    /// `▲` The permission mode `bypass`, always followed by its word: like
    /// [`Glyph::Incomplete`], it asks for attention (no checks run).
    ModeBypass,
}

/// The spinner's frames, in order; the first is [`Glyph::Running`].
pub(crate) const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

impl Glyph {
    #[cfg(test)]
    pub(crate) const ALL: [Glyph; 20] = [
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
        Glyph::ModeDefault,
        Glyph::ModeAuto,
        Glyph::ModeBypass,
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
            Glyph::ModeDefault => "●",
            Glyph::ModeAuto => "◆",
            Glyph::ModeBypass => "▲",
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
            Glyph::ModeDefault => "● ",
            Glyph::ModeAuto => "◆ ",
            Glyph::ModeBypass => "▲ ",
        }
    }

    /// The colour the glyph is drawn in (spec §5). `⊘` is `hint` when you
    /// stopped the turn, an empty meter cell is `line`, a meter at 80% is
    /// `warn`: those callers pick the colour themselves. A mode glyph is in
    /// its mode's own token (§4, §9.3).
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
            Glyph::ModeDefault => Token::ModeDefault,
            Glyph::ModeAuto => Token::ModeAuto,
            Glyph::ModeBypass => Token::ModeBypass,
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

    /// The glyph of permission mode `mode`: `●` default, `◆` auto, `▲`
    /// bypass.
    pub(crate) const fn mode(mode: Mode) -> Glyph {
        match mode {
            Mode::Default => Glyph::ModeDefault,
            Mode::Auto => Glyph::ModeAuto,
            Mode::Bypass => Glyph::ModeBypass,
        }
    }

    /// Permission mode `mode` as it is shown (§9.3): its glyph, a space and
    /// its word, both in the mode's own token.
    pub(crate) fn mode_spans(mode: Mode) -> [Span<'static>; 2] {
        let glyph = Glyph::mode(mode);
        let style = Style::default().fg(theme().get(glyph.token()));
        [
            Span::styled(glyph.as_str(), style),
            Span::styled(format!(" {}", mode.as_str()), style),
        ]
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
