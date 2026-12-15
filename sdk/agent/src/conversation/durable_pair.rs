//! The durable user/answer pair a settled turn leaves, and an answer's text
//! filtered as it is recorded.

use std::sync::Arc;

use model::{Message, Part, Role};
use tracing::warn;

use crate::present::stream_filter::StreamFilter;

/// The durable user/answer pair for a settled turn, taken from the run's new
/// messages so both keep the run and conversation ids they were stamped with.
///
/// The user message is the run's first message: the agent appends exactly the
/// expanded text plus images the model saw. The answer keeps the ids of the
/// run's last assistant message but carries `durable_response` (the filtered,
/// possibly spilled final text), never the tool calls the tail holds. If a
/// run ever returned no user message, the pair is rebuilt from `text` and
/// `images`, stamped with the session as its conversation.
pub(super) fn durable_pair(
    session_id: &str,
    new_messages: Vec<Message>,
    text: &str,
    images: Vec<Part>,
    durable_response: String,
) -> [Message; 2] {
    let conversation_id: Option<Arc<str>> = (!session_id.is_empty()).then(|| Arc::from(session_id));
    let answer_ids = new_messages
        .iter()
        .rev()
        .find(|message| message.role == Role::Assistant)
        .map(|message| (message.run_id.clone(), message.conversation_id.clone()));
    let user = new_messages
        .into_iter()
        .next()
        .filter(|message| message.role == Role::User)
        .unwrap_or_else(|| {
            warn!("the turn returned no user message; rebuilding it from the request");
            crate::present::text::user_message("", text, images)
                .stamped(None, conversation_id.as_ref())
        });
    let (run_id, answer_conversation) =
        answer_ids.unwrap_or_else(|| (user.run_id.clone(), user.conversation_id.clone()));
    let answer = Message::assistant_text(durable_response)
        .stamped(run_id.as_ref(), answer_conversation.as_ref());
    [user, answer]
}

/// The text of the last assistant message, filtered as an answer is: the
/// report a turn that ran out of steps ended on.
pub(super) fn last_assistant_text(messages: &[Message]) -> String {
    messages
        .iter()
        .rev()
        .find(|message| message.role == Role::Assistant)
        .map(|message| filter_text(&message.text_content()))
        .unwrap_or_default()
}

/// Run a complete string through [`StreamFilter`] once (push + flush) to strip
/// leaked reasoning/tool meta-tags before the answer is recorded. Removing
/// text is logged, never silent: markup stripped here leaves only its
/// surrounding blank lines in the saved answer (#38).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn filter_text(s: &str) -> String {
    let mut filter = StreamFilter::new();
    let mut out = filter.push(s);
    out.push_str(&filter.flush());
    if out.len() != s.len() {
        warn!(
            answer_bytes = s.len(),
            removed_bytes = s.len().saturating_sub(out.len()),
            leak_markers = filter.had_leaked,
            "stripped reasoning or tool-call markup from the recorded answer"
        );
    }
    out
}
