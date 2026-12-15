//! A model's reply as the stages of an iteration pass it on: what its stream
//! held, and the iteration's span its calls run in.
//! Its group reads a reply that ends the turn: a text answer and its checks,
//! code quoted as a call, an answer sent back, and a reply left incomplete.

use model::StopReason;

use super::open::open_run::OpenRun;
use super::request::build_assistant_message;
use super::stream::cut_reply::{CutEnding, CutKind};
use super::stream::{StreamStop, StreamedCall};
use super::{AgentError, Deps};

pub(super) mod bounce;
pub(super) mod incomplete;
pub(super) mod quoted_call;
pub(super) mod text_finish;

/// One iteration's reply, from the request that asked for it to what it
/// leads to.
pub(super) struct Reply {
    /// The iteration's span (`agent.iteration`): the calls of the reply run
    /// in it, and it closes when the reply is done with.
    pub(super) span: tracing::Span,
    /// How its stream ended: `Err` for a model or stream error.
    pub(super) result: Result<(), AgentError>,
    /// The text it wrote; empty once [`record_reply`] has put it in the
    /// history.
    pub(super) text: String,
    /// Its thinking blocks, `(content, signature)`, in order; empty once
    /// [`record_reply`] has put them in the history.
    pub(super) thinking: Vec<(String, String)>,
    /// The calls it began, in the order it began them.
    pub(super) calls: Vec<StreamedCall>,
    /// Why the model stopped, as the stream's last frame said.
    pub(super) last_stop: Option<StopReason>,
    /// Why the run stopped the stream itself, if it did.
    pub(super) stop: Option<StreamStop>,
    /// What a cut it had whole calls to run comes to after they run
    /// ([`super::stream::cut_reply::settle_cut`]).
    pub(super) cut_ending: Option<CutEnding>,
}

/// What a recorded reply leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReplyKind {
    /// No tool calls: the turn ends on the text, or goes again, by the
    /// free-text end policies ([`text_finish::finish_text`]).
    Text,
    /// A call to the structured-output finish tool (`_return_output`), at
    /// this index of the calls. It is terminal: when the model calls it
    /// (possibly alongside real tools in the same assistant turn), the
    /// structured output supersedes everything else this turn. Detect it up
    /// front so we (a) honor it as terminal on success and (b) keep the
    /// transcript valid on the repair path — every just-pushed `ToolCall` must
    /// get a matching `ToolResult` before the next request, or the assistant
    /// turn carries orphaned `tool_use` parts and the next request 400s.
    /// Sibling real-tool calls are not executed; they're marked superseded
    /// so their pairing is satisfied without running side effects we'd then
    /// have to reconcile with the final output.
    FinishCall(usize),
    /// Tool calls to run ([`super::tools::tool_calls::run_calls`]).
    Calls,
}

impl Reply {
    /// What the reply leads to, `finish_tool` being the structured-output
    /// finish tool's name.
    pub(super) fn kind(&self, finish_tool: &str) -> ReplyKind {
        if self.calls.is_empty() {
            return ReplyKind::Text;
        }
        match self.calls.iter().position(|call| call.name == finish_tool) {
            Some(index) => ReplyKind::FinishCall(index),
            None => ReplyKind::Calls,
        }
    }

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

/// Assemble the assistant message for this completed turn from the
/// accumulated thinking/text/tool-call stream state (see
/// [`build_assistant_message`]): the reply's text and thinking go into the
/// history. A reply with calls means the model moved on to a tool call:
/// text cut off at the length limit before it is no longer the start of an
/// answer, and an answer it gives next comes after more work than a
/// sent-back one's rewrite (`bounce`).
pub(super) fn record_reply<D: Deps>(run: &mut OpenRun<'_, D>, reply: &mut Reply) {
    let thinking = std::mem::take(&mut reply.thinking);
    let text = std::mem::take(&mut reply.text);
    run.history
        .push(build_assistant_message(thinking, text, &reply.calls));
    if !reply.calls.is_empty() {
        run.state.carried.continued_text.clear();
        run.state.sent_back.moved_on();
    }
}
