//! What a turn is doing now, as the agent's events show it: the live line's
//! label (design spec §7). Nothing here is guessed from timing or token
//! counts: each phase is the last event that proves it, and what no event
//! proves reads `Working`.

use std::time::Instant;

use crate::AgentEvent;

/// The turn's phase, set by each agent event that says what comes next.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// A request is sent and nothing of its reply has come back: the engine
    /// is reading it, which on a local model is most of the wait. The first
    /// of a turn, or the next once the last tool running ended: its result
    /// is the end of that request, and the step row above says what it was.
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
    /// The conversation is being compacted to make room.
    Compacting,
    /// A capability's hook has run past 300 ms (`AgentEvent::HookRunning`):
    /// `label` is the word it gave for it (a plugin's `status_message`), and
    /// `resume` the phase the turn goes back to when the hook ends.
    Hook { label: String, resume: Box<Phase> },
    /// Anything no event names.
    #[default]
    Working,
}

impl Phase {
    /// The live line's word for it, in sentence case like a step's verb.
    pub fn label(&self) -> &str {
        match self {
            Self::Reading => "Reading",
            Self::Thinking => "Thinking",
            Self::Writing => "Writing",
            Self::Calling { .. } => "Calling",
            Self::Running => "Running",
            Self::Compacting => "Compacting",
            Self::Hook { label, .. } => label,
            Self::Working => "Working",
        }
    }

    /// The phase after `event`, from `self`. `tools_running` says whether a
    /// started call has not ended yet, once `event` is applied (calls may run
    /// together). A gauge or a saved session says nothing of what the turn
    /// does, so it leaves the phase as it is; a call being written ends with
    /// the next event that is not a gauge, its response's count at the latest.
    pub fn after(self, event: &AgentEvent, tools_running: bool) -> Self {
        // A hook's word stays up until the hook ends, whatever else is said
        // meanwhile; its end puts the phase back to what it interrupted.
        match (event, self) {
            (AgentEvent::HookRunning { label: Some(label) }, phase) => {
                let resume = match phase {
                    Self::Hook { resume, .. } => resume,
                    other => Box::new(other),
                };
                Self::Hook {
                    label: label.clone(),
                    resume,
                }
            }
            (AgentEvent::HookRunning { label: None }, Self::Hook { resume, .. }) => *resume,
            (AgentEvent::HookRunning { label: None }, other) => other,
            // The run is over (it failed, or it was stopped while the hook
            // ran, and a stopped run says no end of the hook): no hook runs
            // after it, so its word goes with it.
            (AgentEvent::Error { .. } | AgentEvent::TurnIdle, Self::Hook { resume, .. }) => {
                resume.after_event(event, tools_running)
            }
            (_, Self::Hook { label, resume }) => {
                // The hook is still running: events that say nothing of the
                // turn's phase leave its word; the turn moves on under it.
                let moved = resume.after(event, tools_running);
                Self::Hook {
                    label,
                    resume: Box::new(moved),
                }
            }
            (_, other) => other.after_event(event, tools_running),
        }
    }

    fn after_event(self, event: &AgentEvent, tools_running: bool) -> Self {
        match event {
            AgentEvent::HookRunning { .. } => self,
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
            AgentEvent::ToolEnd { .. } => Self::Reading,
            // The run sends the request again: a draft it rejected, a
            // thought cut off, a compaction inside the turn.
            AgentEvent::DraftRejected { .. }
            | AgentEvent::ThinkingCut { .. }
            | AgentEvent::ThinkingRepeat { .. }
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
            // A gate rewrote a call that started: it is still the call
            // that runs next.
            | AgentEvent::ToolArgsRewritten { .. }
            // A running command printing says the call is still running, as
            // the call's start did.
            | AgentEvent::ToolProgress { .. }
            | AgentEvent::UsageUpdate { .. }
            // The stream is quiet: shown as a phase once the live line
            // follows it (#889); until then the phase stands.
            | AgentEvent::StreamQuiet { .. }
            // A request's boundaries say nothing the events around them do
            // not: the read before a reply, the call it ends on.
            | AgentEvent::RequestStart { .. }
            | AgentEvent::RequestEnd { .. }
            // What the trace reads: lulu's own message to the model, a request
            // shed to fit, a rebuild's changes. The request after a nudge says
            // what comes next.
            | AgentEvent::Nudged { .. }
            | AgentEvent::Shed { .. }
            | AgentEvent::ModelChanged { .. }
            | AgentEvent::ToolsChanged { .. }
            | AgentEvent::SlashCommandsUpdated { .. }
            | AgentEvent::SessionSaved { .. }
            | AgentEvent::SessionCleared
            | AgentEvent::SessionSettingChanged { .. }
            | AgentEvent::SessionSettingKept { .. }
            | AgentEvent::SessionReset { .. }
            | AgentEvent::WorkingSetChanged { .. } => self,
        }
    }

    /// The verb of the call being written and when it began, when the
    /// model is writing one of lulu's own tools: the pending step row
    /// (§9.6). `None` while it writes a call it cannot name.
    pub fn pending_call(&self) -> Option<(&str, Instant)> {
        match self {
            Self::Calling {
                verb: Some(verb),
                since,
            } => Some((verb.as_str(), *since)),
            _ => None,
        }
    }
}
