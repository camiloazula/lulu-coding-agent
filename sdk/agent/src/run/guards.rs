//! The guards a call meets before it runs: a gathering call that brings
//! nothing, a poll of a background job, a result that would mislead if read
//! again.

pub(super) mod call_guards;
pub(super) mod gathering;
pub(super) mod poison;
pub(super) mod polling;
