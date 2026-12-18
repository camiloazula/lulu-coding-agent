//! The tool calls of an iteration: a batch gated, dispatched and recorded,
//! the calls a weak model wrote as text recovered, and what the run remembers
//! of the calls it made.

pub(super) mod job_news;
mod print_only;
mod progress_scrub;
pub(super) mod seen_calls;
mod settle;
mod shell_read;
pub(super) mod tool_batch;
pub(super) mod tool_calls;
pub(super) mod tool_dispatch;
pub(super) mod tool_gate;
pub(super) mod tool_recovery;
mod tool_result;
pub(super) mod work_ledger;
