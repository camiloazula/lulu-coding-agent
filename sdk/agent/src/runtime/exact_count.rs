//! Exact counts near a threshold (`docs/design/engines.md`, "Counting"): when
//! a counted request lands close to a context-budget threshold, the engine's
//! own count decides, and it rebases the session's counter for every count
//! after it.

use std::time::Duration;

use capabilities_core::budget::RequestCount;
use capabilities_core::SessionState;
use model::{CompletionRequest, Message, Model, Reasoning, ToolChoice, ToolDef};

/// How long a run waits for the engine's count before it decides on its own:
/// the count is a nicety, never a stall.
const EXACT_COUNT_TIMEOUT: Duration = Duration::from_secs(2);

/// Ask `model` for the exact size of a request of `messages` and `tools`
/// (with the reasoning instruction `reasoning`, which changes how some providers
/// render past reasoning), whose estimate before any correction is
/// `estimate`, and rebase `count` on the answer. The messages are scrubbed
/// first, with the session's own secrets when there is a session: a count
/// request leaves the machine as a turn's does. `None` when the model has no
/// count, or it fails, is late or answers nothing; after two such failures
/// in a row the session stops asking for this model.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
pub(crate) async fn exact_count(
    model: &dyn Model,
    count: &RequestCount,
    mut messages: Vec<Message>,
    tools: Vec<ToolDef>,
    reasoning: Option<Reasoning>,
    estimate: usize,
    session: Option<&SessionState>,
) -> Option<usize> {
    if !count.exact_counts_available(model.name()) {
        return None;
    }
    match session {
        Some(state) => redaction::scrub_messages_for_session(&mut messages, state),
        None => redaction::scrub_messages(&mut messages),
    };
    let request = CompletionRequest {
        messages,
        tools,
        reasoning,
        max_tokens: None,
        tool_choice: ToolChoice::Auto,
    };
    let exact = tokio::time::timeout(EXACT_COUNT_TIMEOUT, model.count_tokens(&request))
        .await
        .ok()
        .flatten()
        .filter(|exact| *exact > 0);
    let Some(exact) = exact else {
        count.exact_count_failed(model.name());
        return None;
    };
    tracing::debug!(
        estimate,
        exact,
        "the engine counted a request near a threshold"
    );
    count.rebase(model.name(), estimate, exact);
    Some(exact)
}
