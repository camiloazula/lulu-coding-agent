//! Lulu's own messages to the model: each time the run adds a message of its
//! own to make the model go on (a reply cut off at the length limit, a call
//! written as text, an action announced and never made, an empty reply, the
//! gathering notice, the note that reads were left out), or sends the same request again, it says so
//! ([`crate::RunEvent::Nudged`], [`crate::AgentEvent::Nudged`]), and the
//! trace draws it between the request that prompted it and the next one.
//!
//! The weak-model guards decide when and what the run sends
//! (`docs/design/weak-model-guards.md`); this only names it. A re-ask that
//! has a word of its own already (a capability sending a draft back,
//! `DraftRejected`) is not a nudge too.

/// Why the run spoke to the model, by the guard that did.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum NudgeKind {
    /// A structured run's reply called no tool to return its output.
    StructuredRepair,
    /// A structured run's output did not match its schema.
    SchemaRepair,
    /// The reply stopped at the length limit: the rest is asked for.
    LengthContinue,
    /// The reply stopped at the length limit while it was still reasoning:
    /// an answer is asked for, without reasoning.
    LengthAnswer,
    /// The reply wrote a tool call as text, so nothing ran.
    MalformedCall,
    /// The reply's last line announced an action ("Let me …", "I'll …")
    /// and it made no tool call.
    Announced,
    /// The reply ended on a colon, introducing something that never came,
    /// and made no tool call.
    EndsWithColon,
    /// The reply trailed off into a run of blank lines and made no tool
    /// call.
    BlankRun,
    /// The server said the model stopped to call a tool, and no call came.
    ToolUseWithoutCall,
    /// The reply was empty: no text, no call.
    EmptyReply,
    /// Two thirds of the run of read and search calls that brought nothing
    /// new, which ends in a refusal, are made.
    Gathering,
    /// The context window began to go without what the model read this turn.
    ReadsShed,
    /// The stream broke while the model was writing a call: the same
    /// request went again, with nothing added.
    Resent,
    /// The run stopped the reply, or it was cut off at the length limit,
    /// while the model was writing a tool call: the call that never arrived
    /// whole is dropped, and the model is told so.
    CallCut,
    /// The run stopped the reply while the model was thinking (the thought
    /// repeated itself, or ran past its limit) on a request that cannot be
    /// asked again any other way: none of it was kept, and the model is told
    /// to act or answer.
    ThinkingStopped,
    /// The turn used up its steps, or kept sending refused calls: the model
    /// is asked, with its tools withdrawn, for a report of what it did.
    FinalReport,
    /// A background job ended that the model had not waited on: its result
    /// goes in the next request.
    JobEnded,
    /// The model gave its answer while a background job it never waited on
    /// still ran, or ended unreported: the answer is held, once, with a note.
    JobRunning,
    /// A one-shot run ended with a background job still running: the run
    /// stopped it, and says so.
    JobStopped,
    /// A background job an earlier turn started ended unnoticed: this turn is
    /// not told, and `wait` gives the result. Recorded here and nowhere in
    /// the conversation.
    JobEndedEarlier,
}

impl NudgeKind {
    /// Every kind, in the order a reader meets them.
    pub const ALL: [Self; 20] = [
        Self::StructuredRepair,
        Self::SchemaRepair,
        Self::LengthContinue,
        Self::LengthAnswer,
        Self::MalformedCall,
        Self::Announced,
        Self::EndsWithColon,
        Self::BlankRun,
        Self::ToolUseWithoutCall,
        Self::EmptyReply,
        Self::Gathering,
        Self::ReadsShed,
        Self::Resent,
        Self::CallCut,
        Self::ThinkingStopped,
        Self::FinalReport,
        Self::JobEnded,
        Self::JobRunning,
        Self::JobStopped,
        Self::JobEndedEarlier,
    ];

    /// The kind's name on the wire (its `serde` name) and in the label of
    /// the note the run sends the model for it
    /// (`<lulu_notice kind="…">`).
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::StructuredRepair => "structured_repair",
            Self::SchemaRepair => "schema_repair",
            Self::LengthContinue => "length_continue",
            Self::LengthAnswer => "length_answer",
            Self::MalformedCall => "malformed_call",
            Self::Announced => "announced",
            Self::EndsWithColon => "ends_with_colon",
            Self::BlankRun => "blank_run",
            Self::ToolUseWithoutCall => "tool_use_without_call",
            Self::EmptyReply => "empty_reply",
            Self::Gathering => "gathering",
            Self::ReadsShed => "reads_shed",
            Self::Resent => "resent",
            Self::CallCut => "call_cut",
            Self::ThinkingStopped => "thinking_stopped",
            Self::FinalReport => "final_report",
            Self::JobEnded => "job_ended",
            Self::JobRunning => "job_running",
            Self::JobStopped => "job_stopped",
            Self::JobEndedEarlier => "job_ended_earlier",
        }
    }

    /// Whether the kind is only recorded: lulu notes it in the trace and adds
    /// nothing to the conversation, so the model was not told
    /// ([`Self::JobEndedEarlier`], and [`Self::JobStopped`], which the run
    /// ended without a model request after it). Its text is what lulu knows.
    #[must_use]
    pub const fn recorded_only(self) -> bool {
        matches!(self, Self::JobEndedEarlier | Self::JobStopped)
    }

    /// The node's word: what lulu did.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Resent => "Lulu sent it again",
            Self::CallCut => "Lulu said the call was cut off",
            Self::ThinkingStopped => "Lulu said the thinking was stopped",
            Self::LengthContinue | Self::LengthAnswer => "Lulu asked for the rest",
            Self::Gathering => "Lulu said how many are left",
            Self::ReadsShed => "Lulu said what was left out",
            Self::FinalReport => "Lulu asked for a report",
            Self::JobEnded => "Lulu said a job ended",
            Self::JobRunning => "Lulu held the answer",
            Self::JobStopped => "Lulu stopped the job",
            Self::JobEndedEarlier => "Lulu noted an earlier job ended",
            _ => "Lulu asked again",
        }
    }

    /// Why, in a few words: the node's title.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::StructuredRepair => "No structured output",
            Self::SchemaRepair => "Output did not match its schema",
            Self::LengthContinue => "Cut off at the length limit",
            Self::LengthAnswer => "Cut off while still reasoning",
            Self::MalformedCall => "A call written as text",
            Self::Announced => "Announced an action, made no call",
            Self::EndsWithColon => "Ended on a colon, made no call",
            Self::BlankRun => "Trailed off into blank lines",
            Self::ToolUseWithoutCall => "Stopped to call a tool, no call came",
            Self::EmptyReply => "Empty reply",
            Self::Gathering => "Reads and searches finding nothing new",
            Self::ReadsShed => "Earlier reads left out",
            Self::Resent => "The stream broke during a call",
            Self::CallCut => "A call was cut off",
            Self::ThinkingStopped => "The thinking was stopped",
            Self::FinalReport => "Out of steps",
            Self::JobEnded => "A background job ended",
            Self::JobRunning => "Answered with a job still running",
            Self::JobStopped => "A background job was stopped",
            Self::JobEndedEarlier => "An earlier turn's job ended",
        }
    }

    /// Why, in full: the page's `Why`.
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::StructuredRepair => {
                "the reply did not call the tool that returns the structured output"
            }
            Self::SchemaRepair => "the structured output the reply gave did not match its schema",
            Self::LengthContinue => "the reply was cut off at the length limit",
            Self::LengthAnswer => {
                "the reply was cut off at the length limit while the model was still reasoning, \
                 before any answer"
            }
            Self::MalformedCall => "the reply wrote a tool call as text, so nothing ran",
            Self::Announced => "the reply announced an action and made no tool call",
            Self::EndsWithColon => {
                "the reply ended on a colon, introducing something that never came, and made no \
                 tool call"
            }
            Self::BlankRun => {
                "the reply trailed off into a run of blank lines and made no tool call"
            }
            Self::ToolUseWithoutCall => {
                "the server said the model stopped to call a tool, and no call arrived"
            }
            Self::EmptyReply => "the reply was empty: no text and no tool call",
            Self::Gathering => {
                "two thirds of the read and search calls in a row that may bring nothing new \
                 were made"
            }
            Self::ReadsShed => {
                "the request went without some of what the model read this turn, to fit the \
                 context window"
            }
            Self::Resent => {
                "the stream broke while the model was writing a tool call, so the call never \
                 arrived whole"
            }
            Self::CallCut => {
                "the reply was stopped, or hit the length limit, while the model was writing a \
                 tool call, so that call never arrived whole and was dropped"
            }
            Self::ThinkingStopped => {
                "the run stopped the reply while the model was thinking, because the thought \
                 repeated itself or ran past its limit, and none of it was kept"
            }
            Self::FinalReport => {
                "the turn used up its steps, or the model kept sending refused calls, so its \
                 tools were withdrawn and it was asked for a report of what it did"
            }
            Self::JobEnded => {
                "a background job ended while the model was working, and it had not waited on \
                 it, so its result was added to the request"
            }
            Self::JobRunning => {
                "the model answered while a background job it had not waited on still ran or \
                 had ended unreported, so its answer was held once, with a note"
            }
            Self::JobStopped => {
                "the run ended with its prompt while a background job still ran, so the run \
                 stopped the job"
            }
            Self::JobEndedEarlier => {
                "a background job an earlier turn started ended, and the model was not told: \
                 `wait` gives its result if it asks"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The label names a kind as the wire does.
    #[test]
    fn a_kinds_id_is_its_serde_name() {
        for kind in NudgeKind::ALL {
            assert_eq!(
                serde_json::to_value(kind).unwrap(),
                serde_json::Value::String(kind.id().to_string()),
                "{kind:?}"
            );
        }
    }

    /// Only the kinds the run notes without telling the model say so.
    #[test]
    fn only_the_noted_kinds_are_recorded_only() {
        let noted: Vec<_> = NudgeKind::ALL
            .into_iter()
            .filter(|kind| kind.recorded_only())
            .collect();
        assert_eq!(noted, [NudgeKind::JobStopped, NudgeKind::JobEndedEarlier]);
    }

    #[test]
    fn every_kind_has_words() {
        for kind in NudgeKind::ALL {
            assert!(!kind.word().is_empty());
            assert!(!kind.title().is_empty());
            assert!(!kind.reason().ends_with('.'), "{kind:?}");
        }
    }
}
