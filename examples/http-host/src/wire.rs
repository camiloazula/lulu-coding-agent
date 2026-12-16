//! The JSON a client and the host exchange. The conversation travels in
//! both directions, so the host keeps nothing between requests.
//!
//! A request is `{history, message}` to start a run or `{history,
//! decisions}` to resume one. The response is a stream of [`Frame`]s that
//! ends with exactly one terminal frame: `output`, `incomplete`, `deferred`,
//! or `error`. The `history` in every terminal frame but `error` is the
//! whole conversation after the run; the client sends it back unchanged with
//! its next request.

use agent::{
    CallDecision, DeferredCall, IncompleteReason, Message, RunEnd, RunError, RunEvent, RunResult,
    Usage,
};
use serde::{Deserialize, Serialize};

/// The body of `POST /turn`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurnRequest {
    /// The conversation so far: empty for a new one, otherwise the
    /// `history` of the previous terminal frame.
    #[serde(default)]
    pub history: Vec<Message>,
    /// A new user message. Starts a run.
    pub message: Option<String>,
    /// Answers to the calls a `deferred` frame listed. Resumes that run.
    pub decisions: Option<Vec<CallDecision>>,
}

/// What a request asks the runner to do.
#[derive(Debug, PartialEq)]
pub enum Input {
    Message(String),
    Decisions(Vec<CallDecision>),
}

/// Why a request carries no one input: its words are the `400`'s body.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum InputError {
    #[error("send either `message` or `decisions`, not both")]
    Both,
    #[error("send `message` to start a run or `decisions` to resume one")]
    Neither,
}

impl TurnRequest {
    /// The history and the one input the request carries.
    ///
    /// # Errors
    ///
    /// When the request carries both a message and decisions, or neither.
    pub fn into_parts(self) -> Result<(Vec<Message>, Input), InputError> {
        match (self.message, self.decisions) {
            (Some(message), None) => Ok((self.history, Input::Message(message))),
            (None, Some(decisions)) => Ok((self.history, Input::Decisions(decisions))),
            (Some(_), Some(_)) => Err(InputError::Both),
            (None, None) => Err(InputError::Neither),
        }
    }
}

/// One server-sent event. Every frame but the last is progress; the last
/// is `output`, `incomplete`, `deferred`, or `error`.
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Frame {
    TextDelta {
        text: String,
    },
    ThinkingDelta {
        text: String,
    },
    ToolStart {
        name: String,
        /// The call as a person reads it (`Read src/main.rs`): its tool's
        /// verb and target, never the raw tool name.
        title: String,
        args: serde_json::Value,
        call_id: String,
    },
    ToolEnd {
        call_id: String,
        result: String,
        /// Which guard of the run refused to run the call, when one did: the
        /// result is then the guard's text for the model, no failure of the
        /// tool.
        #[serde(skip_serializing_if = "Option::is_none")]
        held: Option<agent::Held>,
    },
    Usage {
        input: u32,
        output: u32,
    },
    /// The request a response just answered, counted: the server's reported
    /// prompt size, or lulu's corrected estimate. `window` is `0` when
    /// unknown. One per response, so a client can show a context gauge.
    Context {
        tokens: usize,
        window: usize,
    },
    /// The server read far less of a request than was sent: it cut the
    /// conversation without an error, and old tool output was shed to fit.
    /// `notice` is the line to show the user.
    PromptCut {
        expected: usize,
        reported: usize,
        notice: String,
    },
    /// The model thought past its limit: the stream was stopped, nothing
    /// of the half-reply is kept, and the run asked again without reasoning
    /// or told the model to act or answer. `notice` is the line to show the
    /// user, and says which.
    ThinkingCut {
        thought: usize,
        limit: usize,
        notice: String,
    },
    /// The model's thinking began to repeat itself after `thought` tokens,
    /// `looped` of them the loop: the stream was stopped, nothing of the
    /// half-reply is kept, and the run asked again without reasoning or told
    /// the model to act or answer. `notice` is the line to show the user, and
    /// says which.
    ThinkingRepeat {
        thought: usize,
        looped: usize,
        notice: String,
    },
    /// The reply started repeating itself: the stream was stopped and the
    /// reply ends where the loop began; the last `bytes` of the text frames
    /// sent are the loop (`dropped` tokens, estimated). `notice` is the line
    /// to show the user.
    RepeatCut {
        dropped: usize,
        bytes: usize,
        notice: String,
    },
    /// The run started compacting the saved conversation inside the turn, to
    /// make room for a request (`compacted`, or the error, follows).
    /// `notice` is the line to show the user.
    Compacting {
        notice: String,
    },
    /// The saved conversation was compacted inside the turn, to make room for
    /// a request that would otherwise be refused "context full". `notice` is
    /// the line to show the user.
    Compacted {
        before: usize,
        after: usize,
        notice: String,
    },
    /// The answer streamed since the last tool call (a thought in between
    /// does not end it) was a draft and the model is taking another pass: a
    /// capability rejected it, or the run is asking again after a broken
    /// stream or a thinking cut-off. With `draft_bytes`, the draft is only
    /// the last that many UTF-8 bytes of the text sent: what precedes is the
    /// earlier part of a reply the run keeps.
    FinishRejected {
        capability: String,
        reason: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        draft_bytes: Option<usize>,
    },
    /// The run finished with the model's answer.
    Output {
        text: String,
        history: Vec<Message>,
        usage: Usage,
    },
    /// The run stopped before the model finished: there is no answer, and the
    /// text streamed since the last tool call was unfinished narration.
    /// `notice` is the line to show the user.
    Incomplete {
        reason: IncompleteReason,
        promised: String,
        notice: String,
        history: Vec<Message>,
        usage: Usage,
    },
    /// The run stopped on tool calls that need a decision. None of them ran.
    Deferred {
        calls: Vec<DeferredCall>,
        history: Vec<Message>,
        usage: Usage,
    },
    /// The run failed. The history the client sent is still the one to use.
    Error {
        message: String,
    },
}

impl Frame {
    /// The progress frame for a run event, or `None` for the events the
    /// terminal frame already carries (final output, deferral, done) and for
    /// errors, which the runner returns rather than streams.
    #[must_use]
    pub fn progress(event: RunEvent<String>) -> Option<Self> {
        match event {
            RunEvent::TextDelta(text) => Some(Self::TextDelta { text }),
            RunEvent::ThinkingDelta(text) => Some(Self::ThinkingDelta { text }),
            RunEvent::ToolStart {
                name,
                label,
                args,
                call_id,
            } => Some(Self::ToolStart {
                name,
                title: label.text(),
                args,
                call_id,
            }),
            RunEvent::ToolEnd {
                call_id,
                result,
                held,
            } => Some(Self::ToolEnd {
                call_id,
                result,
                held,
            }),
            RunEvent::UsageUpdate { input, output } => Some(Self::Usage { input, output }),
            RunEvent::FinishRejected {
                capability,
                reason,
                draft_bytes,
            } => Some(Self::FinishRejected {
                capability,
                reason,
                draft_bytes,
            }),
            RunEvent::RequestCounted { tokens, window, .. } => {
                Some(Self::Context { tokens, window })
            }
            RunEvent::PromptCut { expected, reported } => Some(Self::PromptCut {
                expected,
                reported,
                notice: agent::present::prompt_cut(expected, reported),
            }),
            RunEvent::ThinkingCut {
                thought,
                limit,
                recovery,
            } => Some(Self::ThinkingCut {
                thought,
                limit,
                notice: agent::present::thinking_cut(thought, limit, recovery),
            }),
            RunEvent::ThinkingRepeat {
                thought,
                looped,
                recovery,
            } => Some(Self::ThinkingRepeat {
                thought,
                looped,
                notice: agent::present::thinking_repeat(thought, looped, recovery),
            }),
            RunEvent::RepeatCut { dropped, bytes } => Some(Self::RepeatCut {
                dropped,
                bytes,
                notice: agent::present::repeat_cut(dropped),
            }),
            RunEvent::Compacting => Some(Self::Compacting {
                notice: agent::present::COMPACTING.to_string(),
            }),
            RunEvent::Compacted { before, after, .. } => Some(Self::Compacted {
                before,
                after,
                notice: agent::present::compacted(before, after),
            }),
            // A call still being written: its `ToolStart` frame names it once
            // it is whole and dispatched, and a discarded one never is.
            RunEvent::ToolCalling { .. } => None,
            // A stream that went quiet: a live-line hint, not a frame.
            RunEvent::StreamQuiet { .. } => None,
            // The lines a running command has printed: the `ToolEnd` frame
            // carries the whole result.
            RunEvent::ToolProgress { .. } => None,
            // A gate rewrote a call's arguments. This host runs no gate that
            // does (it has no plugins), and a deferred call lists the
            // rewritten ones.
            RunEvent::ToolArgsRewritten { .. } => None,
            // A hook's live word: this host has no live line.
            RunEvent::HookRunning { .. } => None,
            // A request's boundaries: this host draws no trace, and the
            // terminal frame carries the run's usage.
            RunEvent::RequestStart { .. } | RunEvent::RequestEnd { .. } => None,
            // Lulu's own message to the model and a request shed to fit:
            // what a trace draws, which this host has not.
            RunEvent::Nudged { .. } | RunEvent::Shed { .. } => None,
            RunEvent::FinalOutput(_)
            | RunEvent::Deferred(_)
            | RunEvent::TurnIncomplete(_)
            | RunEvent::Done { .. }
            | RunEvent::Error(_) => None,
        }
    }

    /// The terminal frame for a finished run.
    #[must_use]
    pub fn terminal(result: Result<RunResult<String>, RunError>) -> Self {
        match result {
            Ok(RunResult {
                end: RunEnd::Output(text),
                messages,
                usage,
                ..
            }) => Self::Output {
                text,
                history: messages,
                usage,
            },
            Ok(RunResult {
                end: RunEnd::Deferred(calls),
                messages,
                usage,
                ..
            }) => Self::Deferred {
                calls,
                history: messages,
                usage,
            },
            Ok(RunResult {
                end: RunEnd::Incomplete(ending),
                messages,
                usage,
                ..
            }) => Self::Incomplete {
                notice: ending.notice(),
                reason: ending.reason,
                promised: ending.promised,
                history: messages,
                usage,
            },
            Err(error) => Self::Error {
                message: error.to_string(),
            },
        }
    }
}
