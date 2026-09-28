//! The tone of a slash command's result row (`slash/feedback.rs`), until
//! roadmap PR 9 turns those results into notices.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommandResultTone {
    Info,
    Success,
    Warning,
    Error,
}
