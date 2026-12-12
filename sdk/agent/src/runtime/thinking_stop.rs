//! What the run does with a stream it stopped itself in the thinking, or for
//! text that repeated itself.

use std::ops::ControlFlow;

use super::ending::LoopStep;
use super::iteration::{recover_thinking_stop, ThinkingStop};
use super::open_run::OpenRun;
use super::reply::Reply;
use super::stream::StreamStop;
use super::{Deps, RunEvent};

/// A stream the run stopped in the thinking goes again, lowered or told
/// ([`recover_thinking_stop`]); one it stopped for repeated text goes on,
/// cut back, with the cut shown.
pub(super) async fn recover_thinking<D: Deps>(
    run: &mut OpenRun<'_, D>,
    reply: Reply,
) -> ControlFlow<LoopStep, Reply> {
    let iteration_n = run.state.iteration;
    // The model thought past its limit, or its thinking began to
    // repeat itself, and the stream was stopped: drop the half-reply
    // (nothing of it is recorded, so the history stays as it was and
    // no tool call is left half-made). Where the engine can go on
    // with less, the next request asks for a level down or for no
    // thinking, and a stop for the length lowers every request after
    // it; on any other request the same one goes again with a note,
    // and a second stop in a row ends the turn incomplete. The text it
    // streamed first is marked a draft, as a broken stream's is; a
    // call it had begun never ran.
    let thinking_stop = match &reply.stop {
        Some(StreamStop::ThinkingTooLong { thought, limit }) => Some(ThinkingStop::PastLimit {
            thought: *thought,
            limit: *limit,
        }),
        Some(StreamStop::ThinkingRepeated { thought, looped }) => Some(ThinkingStop::Repeated {
            thought: *thought,
            looped: *looped,
        }),
        Some(StreamStop::TextRepeated { .. } | StreamStop::Cut(_)) | None => None,
    };
    if let Some(stop) = thinking_stop {
        return ControlFlow::Break(
            recover_thinking_stop(run, iteration_n, stop, &reply.text).await,
        );
    }

    // The reply started repeating itself and the stream was stopped:
    // the text is already cut back to where the loop began, and the
    // reply goes on as a finished one.
    if let Some(StreamStop::TextRepeated { dropped, bytes }) = reply.stop {
        tracing::warn!(
            run_id = %run.state.run_id,
            step = iteration_n,
            dropped,
            bytes,
            "the reply repeated itself; stopped it and dropped the loop"
        );
        run.events
            .send(RunEvent::RepeatCut { dropped, bytes })
            .await;
    }
    ControlFlow::Continue(reply)
}
