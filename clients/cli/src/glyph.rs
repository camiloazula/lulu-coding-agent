//! The glyph vocabulary: every symbol the TUI uses as a status marker, each
//! with exactly one meaning (design spec §5). Renderers name a [`Glyph`];
//! nothing else writes these symbols as literals, and a test fails if
//! anything does. Colour always comes with a glyph or a word, never alone.
//! The meter's ring (§9.3) reuses two symbols, each always beside its figure:
//! `○` is also an option not chosen and `●` the option chosen.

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
    /// `✻` The model's reasoning: folded, live, and on the status row.
    Reasoning,
    /// `♙` The profile, on the status row.
    Profile,
    /// `!` A provider that does not work, after its name.
    Faulty,
    /// `✓` A step done.
    Done,
    /// `⊙` A step running: still, so the spinner is the one thing that moves.
    StepRunning,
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
    /// `↳` A queued message, waiting for the turn to end.
    Queued,
    /// `○` The context meter with nothing used, always beside its figure.
    MeterEmpty,
    /// `◔` The context meter, up to 37% used.
    MeterQuarter,
    /// `◑` The context meter, 38% to 62% used.
    MeterHalf,
    /// `◕` The context meter, 63% to 87% used.
    MeterThreeQuarters,
    /// `●` The context meter, 88% and more used, always beside its figure.
    MeterFull,
    /// `‖` The permission mode `manual`, always followed by its word.
    ModeManual,
    /// `ϟ` The permission mode `auto`, always followed by its word.
    ModeAuto,
    /// `»` The permission mode `bypass`, always followed by its word.
    ModeBypass,
}

/// The braille spinner's frames, in order: the glyph of a turn working, which
/// the live line draws (design spec §5). Not a [`Glyph`], since it moves; a step
/// running is the still [`Glyph::StepRunning`].
pub(crate) const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

impl Glyph {
    #[cfg(test)]
    pub(crate) const ALL: [Glyph; 27] = [
        Glyph::Prompt,
        Glyph::YourMessage,
        Glyph::Reasoning,
        Glyph::Profile,
        Glyph::Faulty,
        Glyph::Done,
        Glyph::StepRunning,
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
        Glyph::Queued,
        Glyph::MeterEmpty,
        Glyph::MeterQuarter,
        Glyph::MeterHalf,
        Glyph::MeterThreeQuarters,
        Glyph::MeterFull,
        Glyph::ModeManual,
        Glyph::ModeAuto,
        Glyph::ModeBypass,
    ];

    /// The symbol, one terminal cell wide.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Glyph::Prompt => "❯",
            Glyph::YourMessage => "▌",
            Glyph::Reasoning => "✻",
            Glyph::Profile => "♙",
            Glyph::Faulty => "!",
            Glyph::Done => "✓",
            Glyph::StepRunning => "⊙",
            Glyph::Failed => agent::present::glyph::FAILED,
            Glyph::Halted => "⊘",
            Glyph::Incomplete => agent::present::glyph::INCOMPLETE,
            Glyph::Retried => agent::present::glyph::RETRIED,
            Glyph::Notice => agent::present::glyph::NOTICE,
            Glyph::Focus => "›",
            Glyph::Chosen => "●",
            Glyph::Unchosen => "○",
            Glyph::Folded => "▸",
            Glyph::Unfolded => "▾",
            Glyph::Output => "└",
            Glyph::Queued => "↳",
            Glyph::MeterEmpty => "○",
            Glyph::MeterQuarter => "◔",
            Glyph::MeterHalf => "◑",
            Glyph::MeterThreeQuarters => "◕",
            Glyph::MeterFull => "●",
            Glyph::ModeManual => "‖",
            Glyph::ModeAuto => "ϟ",
            Glyph::ModeBypass => "»",
        }
    }

    /// The symbol and one space: the prefix a row starts with. Built from
    /// [`Self::as_str`], the one definition of each symbol.
    pub(crate) fn marker(self) -> String {
        format!("{} ", self.as_str())
    }

    /// The colour the glyph is drawn in (spec §5). `⊘` is `hint` when you
    /// stopped the turn, an empty meter cell is `line`, a meter at 80% is
    /// `warn`: those callers pick the colour themselves. A mode glyph is in
    /// its mode's own token (§4, §9.3).
    pub(crate) const fn token(self) -> Token {
        match self {
            Glyph::Prompt
            | Glyph::YourMessage
            | Glyph::StepRunning
            | Glyph::Focus
            | Glyph::Chosen
            | Glyph::MeterEmpty
            | Glyph::MeterQuarter
            | Glyph::MeterHalf
            | Glyph::MeterThreeQuarters
            | Glyph::MeterFull => Token::Accent,
            Glyph::Done => Token::Ok,
            Glyph::Failed | Glyph::Faulty => Token::Err,
            Glyph::Halted | Glyph::Incomplete => Token::Warn,
            Glyph::Notice => Token::Muted,
            Glyph::Reasoning
            | Glyph::Profile
            | Glyph::Retried
            | Glyph::Unchosen
            | Glyph::Folded
            | Glyph::Unfolded
            | Glyph::Output
            | Glyph::Queued => Token::Hint,
            Glyph::ModeManual => Token::ModeManual,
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

    /// The meter's glyph for `percent` of the context used (§9.3): `○` for
    /// none, `◔` up to 37, `◑` to 62, `◕` to 87, `●` from 88.
    pub(crate) const fn meter(percent: u32) -> Glyph {
        match percent {
            0 => Glyph::MeterEmpty,
            1..=37 => Glyph::MeterQuarter,
            38..=62 => Glyph::MeterHalf,
            63..=87 => Glyph::MeterThreeQuarters,
            _ => Glyph::MeterFull,
        }
    }

    /// The glyph of permission mode `mode`: `‖` manual, `ϟ` auto, `»`
    /// bypass.
    pub(crate) const fn mode(mode: Mode) -> Glyph {
        match mode {
            Mode::Manual => Glyph::ModeManual,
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
            Span::styled(format!(" {}", mode.title()), style),
        ]
    }

    /// The spinner frame for animation step `phase`.
    pub(crate) const fn spinner(phase: usize) -> &'static str {
        SPINNER[phase % SPINNER.len()]
    }
}

impl fmt::Display for Glyph {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[cfg(test)]
pub(crate) mod tests;
