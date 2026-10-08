//! The tags lulu writes into a conversation to say how an earlier turn ended,
//! and that the answer pass of the sanitizer capability removes from a final
//! answer.
//!
//! A small model copies nearby markup, so an answer can echo a marker it was
//! shown. The names are kept here, once, for the crate that writes the markers
//! (`agent`) and the capability that removes them; each side has a test against
//! this list.
//!
//! The live stream filter (`agent`'s `StreamFilter`) hides the same tags from the
//! screen as they stream, outside code, as the sanitizer does from the final
//! answer: a marker quoted in a code block or span passes, and an unclosed
//! mention loses only its tag.

/// The tag names, without angle brackets: `<unfinished_turn>` opens a resumed
/// turn's note, `<turn_cancelled>`, `<turn_errored>` and `<turn_incomplete …>`
/// stand for an earlier turn that ended without an answer.
pub const TURN_MARKER_TAGS: [&str; 4] = [
    "unfinished_turn",
    "turn_cancelled",
    "turn_errored",
    "turn_incomplete",
];
