//! What the model is told when a final answer is sent back.
//!
//! A check that sends an answer back (a capability's `before_finish`) has
//! its words put to the model as a user message, the only kind a chat
//! template has for them. A weak model reads
//! that message as the user correcting it and answers the correction ("You're
//! right — I cited the wrong line …"), and that short reply became the
//! answer while the findings it replaced were lost (session 1ead766d, turn
//! 6). So every sent-back answer's feedback goes to the model in one frame,
//! [`note`]: it is lulu's note, not the user's words, the user has not seen
//! the answer, and the next answer replaces it whole. The answer it is about
//! stays in the history as the assistant message just before the note.

use model::Message;

use super::capability_set::FinishVeto;

impl FinishVeto {
    /// The message the model is sent for this veto: [`note`]. Every
    /// sent-back answer, whatever check sent it, goes to the model through
    /// this.
    pub(super) fn message(&self) -> Message {
        Message::user(note(&self.feedback))
    }
}

/// What the model reads when a check sends its answer back: `feedback`, the
/// check's own words, in lulu's frame.
pub(super) fn note(feedback: &str) -> String {
    format!(
        "Note from lulu (the program running you), not from the user. A check sent your \
         answer above back before the user saw it:\n\n{feedback}\n\nThe user has not seen \
         that answer and will see only your next one, in its place. Make any tool calls you \
         need, then write the complete answer again with this fixed: everything it should \
         say, not only the fix. Do not reply to this note."
    )
}

#[cfg(test)]
mod tests;
