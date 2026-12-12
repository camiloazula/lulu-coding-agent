//! A model's reply as the stages of an iteration pass it on: what its stream
//! held, and the iteration's span its calls run in.

use model::StopReason;

use super::cut_reply::{CutEnding, CutKind};
use super::stream::{StreamStop, StreamedCall};
use super::AgentError;

/// One iteration's reply, from the request that asked for it to what it
/// leads to.
pub(super) struct Reply {
    /// The iteration's span (`agent.iteration`): the calls of the reply run
    /// in it, and it closes when the reply is done with.
    pub(super) span: tracing::Span,
    /// How its stream ended: `Err` for a model or stream error.
    pub(super) result: Result<(), AgentError>,
    /// The text it wrote.
    pub(super) text: String,
    /// Its thinking blocks, `(content, signature)`, in order.
    pub(super) thinking: Vec<(String, String)>,
    /// The calls it began, in the order it began them.
    pub(super) calls: Vec<StreamedCall>,
    /// Why the model stopped, as the stream's last frame said.
    pub(super) last_stop: Option<StopReason>,
    /// Why the run stopped the stream itself, if it did.
    pub(super) stop: Option<StreamStop>,
    /// What a cut it had whole calls to run comes to after they run
    /// ([`super::cut_reply::settle_cut`]).
    pub(super) cut_ending: Option<CutEnding>,
}

impl Reply {
    /// How the reply was cut while a call was being written, if it was (see
    /// `cut_reply`).
    pub(super) fn cut_kind(&self) -> Option<CutKind> {
        CutKind::of(
            &self.result,
            self.last_stop.as_ref(),
            self.stop.as_ref(),
            !self.calls.is_empty(),
        )
    }
}
