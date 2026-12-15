//! [`RunRequest`]: what one run is asked to do, the argument of [`crate::run::Runner::run_request`].

use tokio::sync::mpsc;

use model::{CallDecision, Message, Part};

use crate::run::open::open_run::{Recovery, RunInput};
use crate::run::RunEvent;

/// What one run is asked to do: answer a prompt ([`Self::prompt`]) or resume
/// the deferred calls a run ended on ([`Self::resume`]), over a history,
/// with its events forwarded to a sink when one is given.
pub struct RunRequest<'a, O> {
    pub(super) input: RunInput,
    pub(super) history: &'a [Message],
    pub(super) events: Option<mpsc::Sender<RunEvent<O>>>,
}

// By hand: a derive would ask `O: Debug`, and no field holds an `O`. It
// shows the kind of input and how many images and messages it carries, not
// the prompt, the images or the history.
impl<O> std::fmt::Debug for RunRequest<'_, O> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (input, images) = match &self.input {
            RunInput::Prompt { images, .. } => ("prompt", images.len()),
            RunInput::Resume(_) => ("resume", 0),
        };
        formatter
            .debug_struct("RunRequest")
            .field("input", &input)
            .field("images", &images)
            .field("history", &self.history.len())
            .field("events", &self.events)
            .finish_non_exhaustive()
    }
}

impl<'a, O> RunRequest<'a, O> {
    /// Answer the user message `text`, over an empty history until
    /// [`Self::history`] gives one.
    pub fn prompt(text: &str) -> Self {
        Self::of(RunInput::Prompt {
            text: text.to_string(),
            images: Vec::new(),
            recovery: None,
        })
    }

    /// Resume a run that ended [`crate::run::RunEnd::Deferred`]: the history
    /// ([`Self::history`]) is that run's [`crate::run::AgentResult::messages`] (or
    /// the same conversation reloaded from anywhere, since nothing is kept in
    /// process), and `decisions` answer some or all of the deferred calls by
    /// their original ids.
    ///
    /// The unanswered tool calls at the end of the history run first, through
    /// the same gates as any call: the approval gate honours a decision, and
    /// a call left without one is gated again (and may defer again). Their
    /// results are appended as a new message, then the model loop continues.
    /// The run fails with [`crate::run::AgentError::Resume`], before any hook
    /// fires, when the history does not end on unanswered tool calls or a
    /// decision names another call.
    pub fn resume(decisions: Vec<CallDecision>) -> Self {
        Self::of(RunInput::Resume(decisions))
    }

    fn of(input: RunInput) -> Self {
        Self {
            input,
            history: &[],
            events: None,
        }
    }

    /// The user message also carries `images` (already-encoded
    /// [`Part::Image`] values), so a vision-capable provider receives the
    /// pixels. A resume sends no message: there they are not used.
    #[must_use]
    pub fn images(mut self, images: Vec<Part>) -> Self {
        if let RunInput::Prompt {
            images: carried, ..
        } = &mut self.input
        {
            *carried = images;
        }
        self
    }

    /// The conversation the run continues.
    #[must_use]
    pub fn history(self, history: &'a [Message]) -> Self {
        Self { history, ..self }
    }

    /// Forward every intermediate [`RunEvent`] to `events` as it happens, so
    /// a caller can render the run live while still receiving the assembled
    /// final result. The loop sends straight to `events` and waits for room:
    /// a full channel holds the run until the caller reads, so the caller
    /// must read the events while the run goes, never only after it returns
    /// (a run that sends more than the channel holds would wait for good). A
    /// closed sink is not fatal: its events are dropped, and the run completes
    /// and reports its usage.
    #[must_use]
    pub fn events(self, events: mpsc::Sender<RunEvent<O>>) -> Self {
        self.events_opt(Some(events))
    }

    /// [`Self::events`] when there is a sink, none otherwise.
    #[must_use]
    pub(crate) fn events_opt(self, events: Option<mpsc::Sender<RunEvent<O>>>) -> Self {
        Self { events, ..self }
    }

    /// Resume the session's unfinished last turn as `recovery` says: the
    /// conversation layer's way into every turn it runs. A resume of deferred
    /// calls has no message to resume a turn with: there it is not used.
    #[must_use]
    pub(crate) fn recovery(mut self, recovery: Recovery) -> Self {
        if let RunInput::Prompt { recovery: slot, .. } = &mut self.input {
            *slot = Some(recovery);
        }
        self
    }
}
