//! What a turn is doing now, as the agent's events show it: the live line's
//! label (design spec §7). Nothing here is guessed from timing or token
//! counts: each phase is the last event that proves it, and what no event
//! proves reads `Working`.

use std::time::Instant;

use agent::AgentEvent;

/// The turn's phase, set by each agent event that says what comes next.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Phase {
    /// A request is sent and nothing of its reply has come back: the engine
    /// is reading it, which on a local model is most of the wait.
    Reading,
    /// Reasoning is streaming.
    Thinking,
    /// Answer text is streaming.
    Writing,
    /// The model is writing a tool call, its arguments still streaming:
    /// `verb` is the tool's declared verb when it is one of lulu's own
    /// (`AgentEvent::ToolCalling`), `since` when it began.
    Calling {
        verb: Option<String>,
        since: Instant,
    },
    /// A tool runs, and nothing streams.
    Running,
    /// A tool's result went back to the model, and nothing of its reply has
    /// come back yet.
    ReadingResult,
    /// The conversation is being compacted to make room.
    Compacting,
    /// Anything no event names.
    #[default]
    Working,
}

impl Phase {
    /// The live line's word for it, in sentence case like a step's verb.
    pub(crate) const fn label(&self) -> &'static str {
        match self {
            Self::Reading => "Reading",
            Self::Thinking => "Thinking",
            Self::Writing => "Writing",
            Self::Calling { .. } => "Calling",
            Self::Running => "Running",
            Self::ReadingResult => "Reading the result",
            Self::Compacting => "Compacting",
            Self::Working => "Working",
        }
    }

    /// The phase after `event`, from `self`. `tools_running` says whether a
    /// started call has not ended yet, once `event` is applied (calls may run
    /// together). A gauge or a saved session says nothing of what the turn
    /// does, so it leaves the phase as it is; a call being written ends with
    /// the next event that is not a gauge, its response's count at the latest.
    pub(crate) fn after(self, event: &AgentEvent, tools_running: bool) -> Self {
        match event {
            // Whitespace alone shows nothing: it keeps an answer `Writing`,
            // and otherwise ends what came before (a thought, the read)
            // without proving that text is being written. Seen live: a model
            // sends a blank line between its thought and its call.
            AgentEvent::TextDelta { data } if data.trim().is_empty() => match self {
                Self::Writing => Self::Writing,
                _ => Self::Working,
            },
            AgentEvent::TextDelta { .. } => Self::Writing,
            AgentEvent::ThinkingDelta { .. } => Self::Thinking,
            AgentEvent::ToolCalling { verb } => Self::Calling {
                verb: verb.clone(),
                since: Instant::now(),
            },
            AgentEvent::ToolStart { .. } => Self::Running,
            AgentEvent::ToolEnd { .. } if tools_running => Self::Running,
            AgentEvent::ToolEnd { .. } => Self::ReadingResult,
            // The run sends the request again: a draft it rejected, a
            // thought cut off, a compaction inside the turn.
            AgentEvent::DraftRejected { .. }
            | AgentEvent::ThinkingCut { .. }
            | AgentEvent::Compacted { .. } => Self::Reading,
            AgentEvent::Compacting => Self::Compacting,
            // A reply is over: what the run does next has no event yet.
            AgentEvent::ContextUsage { .. }
            | AgentEvent::PromptCut { .. }
            | AgentEvent::RepeatCut { .. }
            | AgentEvent::TurnIncomplete { .. }
            | AgentEvent::Done { .. }
            | AgentEvent::TurnIdle
            | AgentEvent::Error { .. } => Self::Working,
            // The call waits on the person; the step row says which.
            AgentEvent::ApprovalRequest { .. }
            | AgentEvent::UsageUpdate { .. }
            | AgentEvent::SlashCommandsUpdated { .. }
            | AgentEvent::SessionSaved { .. }
            | AgentEvent::SessionCleared
            | AgentEvent::SessionSettingChanged { .. } => self,
        }
    }

    /// The verb of the call being written and when it began, when the
    /// model is writing one of lulu's own tools: the pending step row
    /// (§9.6). `None` while it writes a call it cannot name.
    pub(crate) fn pending_call(&self) -> Option<(&str, Instant)> {
        match self {
            Self::Calling {
                verb: Some(verb),
                since,
            } => Some((verb.as_str(), *since)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
