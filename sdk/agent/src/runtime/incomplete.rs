//! The third way a turn ends: **incomplete**. Beside an answer and an error,
//! a run can stop because the model did not finish what it started, after the
//! loop's one retry for that cause was spent. The run says so instead of
//! passing the unfinished text off as the answer.

use serde::Serialize;

/// The title of an incomplete turn, the words its notice starts with.
pub(crate) const TITLE: &str = "Stopped before finishing";
/// The title once recovery is spent (the second strike).
pub(crate) const TITLE_AGAIN: &str = "Stopped again before finishing";

/// Why a turn ended incomplete. Each cause had one retry inside the turn
/// before the run gave up on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncompleteReason {
    /// The reply announced an action but made no tool call (or stopped to
    /// call a tool and carried none), again after its one nudge.
    Stalled,
    /// The reply was cut off at the length limit, again after one request to
    /// continue.
    MaxTokens,
    /// The stream broke during a tool call, again after the request was sent
    /// once more.
    Truncated,
    /// The turn used up its steps (`max_iterations`). The model was asked, with
    /// its tools withdrawn, for a report of what it found and did, and that
    /// report is the turn's last message.
    IterationCap,
    /// The model kept sending tool calls the guards refused. As at the step
    /// limit, it was asked for a report with its tools withdrawn.
    RepeatLoop,
    /// Lulu stopped the reply twice in a row, for reasons that differ or
    /// while the model was writing a tool call (the stream went silent, or the
    /// call's arguments looped), or a stopped thought followed a cut call.
    CutOff,
    /// Lulu stopped the reply twice in a row while the model was thinking
    /// (the thought repeated itself or ran past its limit), on a request that
    /// cannot be asked again without that thinking. A stopped thought and a
    /// cut call in a row are [`Self::CutOff`].
    ThinkingStopped,
}

impl IncompleteReason {
    /// Every reason, in declaration order.
    pub const ALL: [Self; 7] = [
        Self::Stalled,
        Self::MaxTokens,
        Self::Truncated,
        Self::IterationCap,
        Self::RepeatLoop,
        Self::CutOff,
        Self::ThinkingStopped,
    ];

    /// The stable spelling the journal and the wire use.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stalled => "stalled",
            Self::MaxTokens => "max_tokens",
            Self::Truncated => "truncated",
            Self::IterationCap => "iteration_cap",
            Self::RepeatLoop => "repeat_loop",
            Self::CutOff => "cut_off",
            Self::ThinkingStopped => "thinking_stopped",
        }
    }

    /// Whether the turn's last message is a report the model wrote when its
    /// tools were withdrawn (the step limit, a loop of refused calls): the
    /// conversation keeps it with the marker, where another reason keeps the
    /// marker alone.
    #[must_use]
    pub fn has_report(self) -> bool {
        matches!(self, Self::IterationCap | Self::RepeatLoop)
    }

    /// The reason spelled `name` ([`Self::as_str`]), if any.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|reason| reason.as_str() == name)
    }

    /// The one line every frontend shows for an incomplete turn, so the
    /// terminal, an editor and a script read the same words. `promised` is
    /// what the model said it would do (for a stall, the line it ended on;
    /// for a broken stream, the tool it was calling); it may be empty.
    #[must_use]
    pub fn notice(self, promised: &str) -> String {
        if self.has_report() {
            return format!(
                "{TITLE}: {}. What it found so far is above; send a message to go on.",
                self.detail(promised)
            );
        }
        format!(
            "{TITLE}: {}. Send a message to try again.",
            self.detail(promised)
        )
    }

    /// The line shown instead of [`Self::notice`] when the turn that stopped
    /// had already resumed an unfinished one: the second strike, after which
    /// nothing resumes it on its own.
    #[must_use]
    pub fn give_up_notice(self, promised: &str) -> String {
        format!(
            "{TITLE_AGAIN}: {}. Lulu will not resume this on its own: \
             /retry to run the question again from scratch, rephrase it, or switch to a \
             stronger model.",
            self.detail(promised)
        )
    }

    /// What went wrong, as a clause: the middle of [`Self::notice`].
    #[must_use]
    pub fn detail(self, promised: &str) -> String {
        let promised = promised.trim();
        match self {
            Self::Stalled if promised.is_empty() => {
                "it said it would act but made no tool call".to_string()
            }
            Self::Stalled => format!("it said \"{promised}\" but made no tool call"),
            Self::MaxTokens => "the reply was cut off at the length limit twice".to_string(),
            Self::Truncated if promised.is_empty() => {
                "the stream broke twice during a tool call".to_string()
            }
            Self::Truncated => {
                format!("the stream broke twice while it was calling `{promised}`")
            }
            Self::IterationCap if promised.is_empty() => {
                "it used up its steps for one turn".to_string()
            }
            Self::IterationCap => format!("it used up its {promised} steps for one turn"),
            Self::RepeatLoop => {
                "it kept sending tool calls that were refused as repeats".to_string()
            }
            Self::CutOff => "the reply was cut off twice in a row (at the length limit, the \
                 stream broke or went quiet, or a tool call or the thinking began to repeat \
                 itself or ran too long)"
                .to_string(),
            Self::ThinkingStopped => "its thinking was stopped repeatedly, for repeating \
                 itself or running too long, and its last attempt made no call and gave no answer"
                .to_string(),
        }
    }
}

/// The first non-blank line of `text`, trimmed: how every frontend shows a
/// message that may run to several lines in one (a rejected draft's
/// `AgentEvent::DraftRejected` reason, a command's error), and the one line
/// the log and the journal keep of a capability's feedback.
#[must_use]
pub fn first_line(text: &str) -> &str {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("")
}

/// A turn that ended without finishing: why, and what the model had promised
/// to do. Carried by [`super::RunEnd::Incomplete`] and
/// [`super::RunEvent::TurnIncomplete`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct TurnIncomplete {
    pub reason: IncompleteReason,
    /// What the model said it would do, or the tool it was calling; may be
    /// empty.
    pub promised: String,
    /// The turn had already resumed an unfinished one, so this is the second
    /// strike: nothing resumes it on its own any more.
    pub recovery_spent: bool,
}

impl TurnIncomplete {
    /// The problem's title every frontend shows (design spec §9.10):
    /// `Stopped before finishing`, or `Stopped again before finishing` once
    /// recovery is spent. [`Self::notice`] starts with it.
    #[must_use]
    pub fn title(&self) -> &'static str {
        if self.recovery_spent {
            TITLE_AGAIN
        } else {
            TITLE
        }
    }

    /// What every frontend shows: [`IncompleteReason::notice`], or
    /// [`IncompleteReason::give_up_notice`] once recovery is spent.
    #[must_use]
    pub fn notice(&self) -> String {
        if self.recovery_spent {
            self.reason.give_up_notice(&self.promised)
        } else {
            self.reason.notice(&self.promised)
        }
    }

    /// See [`IncompleteReason::detail`].
    #[must_use]
    pub fn detail(&self) -> String {
        self.reason.detail(&self.promised)
    }

    /// The journal summary: `"<reason>"`, or `"<reason>: <promised>"`.
    #[must_use]
    pub fn summary(&self) -> String {
        if self.promised.is_empty() {
            self.reason.as_str().to_string()
        } else {
            format!("{}: {}", self.reason.as_str(), self.promised)
        }
    }
}

/// What a stalled reply promised: its last non-blank line, trimmed and cut to
/// [`PROMISE_MAX_CHARS`] characters.
pub(super) fn promised_action(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .rev()
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let mut promised: String = line.chars().take(PROMISE_MAX_CHARS).collect();
    if line.chars().count() > PROMISE_MAX_CHARS {
        promised.push('…');
    }
    promised
}

/// The longest promise kept, in characters: one short line.
const PROMISE_MAX_CHARS: usize = 160;

#[cfg(test)]
mod tests {
    use super::*;

    /// One line of a message that may run to several: the first non-blank
    /// one, trimmed, and nothing for a blank message.
    #[test]
    fn first_line_is_the_first_non_blank_line_trimmed() {
        assert_eq!(
            first_line("\n  \n  Grounding: no read of x.rs  \nmore"),
            "Grounding: no read of x.rs"
        );
        assert_eq!(first_line("one"), "one");
        assert_eq!(first_line(" \n\t\n"), "");
    }

    /// The title is the one home of the problem's words: every notice starts
    /// with it, and the second strike has its own.
    #[test]
    fn every_notice_starts_with_its_title() {
        for reason in IncompleteReason::ALL {
            for recovery_spent in [false, true] {
                let ending = TurnIncomplete {
                    reason,
                    promised: "Let me look:".to_string(),
                    recovery_spent,
                };
                let notice = ending.notice();
                assert!(
                    notice.starts_with(&format!("{}: ", ending.title())),
                    "{notice}"
                );
            }
        }
        let ending = |recovery_spent| TurnIncomplete {
            reason: IncompleteReason::Stalled,
            promised: String::new(),
            recovery_spent,
        };
        assert_eq!(ending(false).title(), "Stopped before finishing");
        assert_eq!(ending(true).title(), "Stopped again before finishing");
    }

    #[test]
    fn every_reason_has_its_own_spelling() {
        let spellings: Vec<_> = IncompleteReason::ALL
            .iter()
            .map(|reason| reason.as_str())
            .collect();
        assert_eq!(
            spellings,
            [
                "stalled",
                "max_tokens",
                "truncated",
                "iteration_cap",
                "repeat_loop",
                "cut_off",
                "thinking_stopped"
            ]
        );
        for reason in IncompleteReason::ALL {
            assert_eq!(
                serde_json::to_value(reason).expect("reasons serialize"),
                serde_json::json!(reason.as_str())
            );
        }
    }

    #[test]
    fn the_notice_names_what_was_promised() {
        assert_eq!(
            IncompleteReason::Stalled.notice("Let me read the remaining crates:"),
            "Stopped before finishing: it said \"Let me read the remaining crates:\" but \
             made no tool call. Send a message to try again."
        );
        assert_eq!(
            IncompleteReason::Stalled.notice(""),
            "Stopped before finishing: it said it would act but made no tool call. \
             Send a message to try again."
        );
        assert_eq!(
            IncompleteReason::Truncated.notice("read"),
            "Stopped before finishing: the stream broke twice while it was calling `read`. \
             Send a message to try again."
        );
        assert!(IncompleteReason::Truncated
            .notice(" ")
            .contains("the stream broke twice during a tool call"));
        assert!(IncompleteReason::MaxTokens
            .notice("")
            .contains("cut off at the length limit"));
    }

    /// A turn that ran out of steps, or of calls the guards would let it make,
    /// says what happened and that its report is above.
    #[test]
    fn a_turn_that_ran_out_says_its_report_is_above() {
        assert!(IncompleteReason::IterationCap.has_report());
        assert!(IncompleteReason::RepeatLoop.has_report());
        assert!(!IncompleteReason::Stalled.has_report());
        assert_eq!(
            IncompleteReason::IterationCap.notice("100"),
            "Stopped before finishing: it used up its 100 steps for one turn. What it found \
             so far is above; send a message to go on."
        );
        assert!(IncompleteReason::RepeatLoop
            .notice("")
            .contains("refused as repeats"));
        let capped = TurnIncomplete {
            reason: IncompleteReason::IterationCap,
            promised: "100".into(),
            recovery_spent: false,
        };
        assert_eq!(capped.summary(), "iteration_cap: 100");
    }

    #[test]
    fn the_summary_leaves_out_an_empty_promise() {
        let stalled = TurnIncomplete {
            reason: IncompleteReason::Stalled,
            promised: "Let me read:".into(),
            recovery_spent: false,
        };
        assert_eq!(stalled.summary(), "stalled: Let me read:");
        assert_eq!(
            stalled.notice(),
            IncompleteReason::Stalled.notice("Let me read:")
        );
        let cut = TurnIncomplete {
            reason: IncompleteReason::MaxTokens,
            promised: String::new(),
            recovery_spent: false,
        };
        assert_eq!(cut.summary(), "max_tokens");
    }

    #[test]
    fn a_reply_lulu_stopped_twice_says_so() {
        let cut = IncompleteReason::CutOff;
        assert!(!cut.has_report());
        assert!(
            cut.detail("")
                .starts_with("the reply was cut off twice in a row"),
            "{}",
            cut.detail("")
        );
    }

    #[test]
    fn every_reason_parses_back_from_its_spelling() {
        for reason in IncompleteReason::ALL {
            assert_eq!(IncompleteReason::parse(reason.as_str()), Some(reason));
        }
        assert_eq!(IncompleteReason::parse("stalled: x"), None);
    }

    #[test]
    fn the_second_strike_says_plainly_what_to_do_next() {
        let again = TurnIncomplete {
            reason: IncompleteReason::Stalled,
            promised: "Let me read the rest:".into(),
            recovery_spent: true,
        };
        assert_eq!(
            again.notice(),
            "Stopped again before finishing: it said \"Let me read the rest:\" but made no \
             tool call. Lulu will not resume this on its own: /retry to run the question \
             again from scratch, rephrase it, or switch to a stronger model."
        );
        assert_eq!(
            again.summary(),
            "stalled: Let me read the rest:",
            "the journal summary is the same on either strike"
        );
    }

    #[test]
    fn the_promise_is_the_last_line_cut_short() {
        assert_eq!(
            promised_action("I looked.\n\n  Let me read the rest:  \n\n"),
            "Let me read the rest:"
        );
        assert_eq!(promised_action(""), "");
        let long = "x".repeat(PROMISE_MAX_CHARS + 5);
        let promised = promised_action(&long);
        assert_eq!(promised.chars().count(), PROMISE_MAX_CHARS + 1);
        assert!(promised.ends_with('…'));
    }
}
