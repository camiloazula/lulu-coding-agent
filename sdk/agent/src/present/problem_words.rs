//! The problems a turn ends in, with their titles and the commands that fix them.

use super::{glyph, FACT_SEPARATOR};

/// A problem a turn ends in (§9.10), for its title and the commands that
/// fix it. Each frontend adds the cause and its own way to redo the turn
/// (the TUI's `enter`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The model stopped before finishing; `again` on the second strike,
    /// when nothing resumes the turn on its own any more.
    Incomplete { again: bool },
    /// The run failed.
    Failed,
    /// The model's server ran out of memory for the request.
    OutOfMemory,
    /// The session layer could not run the turn.
    NotRun,
    /// The agent itself stopped: nothing in the session can run again.
    AgentGone,
}

/// A command that fixes a problem and what it does: `/retry start over`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hint {
    pub command: &'static str,
    pub words: &'static str,
}

const RETRY_START_OVER: Hint = Hint {
    command: "/retry",
    words: "start over",
};
const MODEL_TRY_ANOTHER: Hint = Hint {
    command: "/model",
    words: "try another model",
};
const MODEL_CHANGE_PROVIDER: Hint = Hint {
    command: "/model",
    words: "change provider",
};
const COMPACT_SHRINK: Hint = Hint {
    command: "/compact",
    words: "shrink the conversation",
};
const MODEL_CAP_WINDOW: Hint = Hint {
    command: "/model",
    words: "cap the context window",
};
const EXIT_QUIT: Hint = Hint {
    command: "/exit",
    words: "quit",
};

impl Problem {
    /// Every problem, the second strike included.
    pub const ALL: [Self; 6] = [
        Self::Incomplete { again: false },
        Self::Incomplete { again: true },
        Self::Failed,
        Self::OutOfMemory,
        Self::NotRun,
        Self::AgentGone,
    ];

    /// The problem a turn's [`crate::AgentEvent::Error`] is, by its source;
    /// `None` for a cancel, which is a stop, not a problem.
    #[must_use]
    pub const fn of_error(source: crate::AgentErrorSource) -> Option<Self> {
        match source {
            crate::AgentErrorSource::Run => Some(Self::Failed),
            crate::AgentErrorSource::OutOfMemory => Some(Self::OutOfMemory),
            crate::AgentErrorSource::Agent => Some(Self::NotRun),
            crate::AgentErrorSource::Cancel => None,
        }
    }

    /// The problem a turn that failed ([`crate::turn::Block::Failed`]) is,
    /// by where it failed.
    #[must_use]
    pub const fn of_failure(failure: crate::turn::Failure) -> Self {
        match failure {
            crate::turn::Failure::Run => Self::Failed,
            crate::turn::Failure::OutOfMemory => Self::OutOfMemory,
            crate::turn::Failure::Session => Self::NotRun,
        }
    }

    /// The problem an incomplete turn is.
    #[must_use]
    pub const fn incomplete(ending: &crate::TurnIncomplete) -> Self {
        Self::Incomplete {
            again: ending.recovery_spent,
        }
    }

    /// The title after the glyph: `Stopped before finishing`, `The turn
    /// failed`, `The server ran out of memory`, `Lulu could not run the
    /// turn`, `The agent stopped unexpectedly`.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Incomplete { again: false } => crate::runtime::INCOMPLETE_TITLE,
            Self::Incomplete { again: true } => crate::runtime::INCOMPLETE_TITLE_AGAIN,
            Self::Failed => "The turn failed",
            Self::OutOfMemory => "The server ran out of memory",
            Self::NotRun => "Lulu could not run the turn",
            Self::AgentGone => "The agent stopped unexpectedly",
        }
    }

    /// The commands after the frontend's own redo, in order. A server out of
    /// memory needs a smaller prompt: shrink the conversation now, or cap the
    /// window so lulu keeps it smaller from here on.
    #[must_use]
    pub const fn hints(self) -> &'static [Hint] {
        match self {
            Self::Incomplete { .. } => &[RETRY_START_OVER, MODEL_TRY_ANOTHER],
            Self::Failed | Self::NotRun => &[MODEL_CHANGE_PROVIDER],
            Self::OutOfMemory => &[COMPACT_SHRINK, MODEL_CAP_WINDOW],
            Self::AgentGone => &[EXIT_QUIT],
        }
    }

    /// What a frontend with buttons offers after this problem, first the one
    /// to press (§9.10): the way to redo the turn where there is one
    /// ([`Self::redo`]), then one for each command of [`Self::hints`] that is
    /// an action (`/exit` is not).
    #[must_use]
    pub const fn ways(self) -> &'static [Way] {
        match self {
            Self::Incomplete { again: false } => {
                &[Way::Resume, Way::StartOver, Way::TryAnotherModel]
            }
            Self::Incomplete { again: true } => &[Way::StartOver, Way::TryAnotherModel],
            Self::Failed => &[Way::TryAgain, Way::ChangeProvider],
            Self::OutOfMemory => &[Way::TryAgain, Way::Compact, Way::CapWindow],
            Self::NotRun => &[Way::ChangeProvider],
            Self::AgentGone => &[],
        }
    }

    /// The glyph before the title: `▲` for a turn that stopped early, `✗`
    /// for a failure.
    #[must_use]
    pub const fn glyph(self) -> &'static str {
        match self {
            Self::Incomplete { .. } => glyph::INCOMPLETE,
            Self::Failed | Self::OutOfMemory | Self::NotRun | Self::AgentGone => glyph::FAILED,
        }
    }

    /// How a frontend without the TUI's `enter` offers the redo, in words
    /// that name what to do, never a key: `send a message to resume` (a
    /// first stall), `/retry try again` (a failed run). `None` where the
    /// TUI offers no redo either.
    #[must_use]
    pub const fn redo(self) -> Option<&'static str> {
        match self {
            Self::Incomplete { again: false } => Some("send a message to resume"),
            Self::Failed | Self::OutOfMemory => Some("/retry try again"),
            Self::Incomplete { again: true } | Self::NotRun | Self::AgentGone => None,
        }
    }

    /// The problem as plain text (§8: glyph and title, one line of cause,
    /// then the way forward), for a frontend that draws no rows:
    ///
    /// ```text
    /// ▲ Stopped before finishing
    /// It said "Let me read the rest:" but made no tool call.
    /// send a message to resume · /retry start over · /model try another model
    /// ```
    ///
    /// With `hints` false the way-forward line is left out.
    #[must_use]
    pub fn text(self, cause: &str, hints: bool) -> String {
        let mut lines = vec![format!("{} {}", self.glyph(), self.title())];
        let cause = sentence(cause);
        if !cause.is_empty() {
            lines.push(cause);
        }
        if hints {
            let way: Vec<String> = self
                .redo()
                .map(str::to_string)
                .into_iter()
                .chain(
                    self.hints()
                        .iter()
                        .map(|hint| format!("{} {}", hint.command, hint.words)),
                )
                .collect();
            if !way.is_empty() {
                lines.push(way.join(FACT_SEPARATOR));
            }
        }
        lines.join("\n")
    }
}

/// One thing a button after a problem does (§9.10): the same ways the TUI
/// offers as `enter` and as commands, worded for a button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// Send the message that resumes the turn that stopped early.
    Resume,
    /// Run the question that failed again (`/retry`).
    TryAgain,
    /// Run the last question again from scratch (`/retry`).
    StartOver,
    /// Choose another model (`/model`).
    TryAnotherModel,
    /// Choose another provider (`/model`).
    ChangeProvider,
    /// Shrink the conversation (`/compact`).
    Compact,
    /// Cap the model's context window so lulu keeps requests smaller
    /// (`/model`).
    CapWindow,
}

impl Way {
    /// The button's label; one that opens a chooser ends in `…`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Resume => "Resume",
            Self::TryAgain => "Try again",
            Self::StartOver => "Start over",
            Self::TryAnotherModel => "Try another model…",
            Self::ChangeProvider => "Change provider…",
            Self::Compact => "Compact the conversation",
            Self::CapWindow => "Cap the context window…",
        }
    }

    /// The command that does the same, as the TUI offers it; `None` for
    /// resuming, which is any message.
    #[must_use]
    pub const fn command(self) -> Option<&'static str> {
        match self {
            Self::Resume => None,
            Self::TryAgain | Self::StartOver => Some("/retry"),
            Self::TryAnotherModel | Self::ChangeProvider | Self::CapWindow => Some("/model"),
            Self::Compact => Some("/compact"),
        }
    }
}

/// `text` as a sentence (§8's one line of cause): its whitespace folded,
/// its first letter upper case (a mixed-case first word, a name like `oMLX`,
/// keeps its spelling), a full stop at the end.
#[must_use]
pub fn sentence(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    // A first word already in mixed case is a name (`oMLX`, `iOS`, `macOS`)
    // and keeps its spelling.
    let first_word = text.split(' ').next().unwrap_or("");
    let named = first_word.chars().skip(1).any(char::is_uppercase);
    let mut out: String = if named {
        text.clone()
    } else {
        first.to_uppercase().chain(chars).collect()
    };
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}
