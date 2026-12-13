//! What a conversation keeps and how it fits the model's context window, below
//! `capabilities-core`: `budget` (the window plan and what is shed to fit it),
//! `spill` (tool results kept in files, and whether they are still fresh),
//! `memory` (the session memory store's contract and layout), `history` (what a
//! session did, read back as a digest) and the history maintainer contract.
//! `capabilities-core` re-exports all of it: a caller names it there.

use session_state::{RecoverPoisonedLock, SessionState};
use shell_syntax::{classify_shell_line, ShellLine, ShellLineKind, ShellScope};
use tool_types::{defang, error_essentials, mark_hostile, ToolCode, ToolIdentity, ToolResponse};
use workspace_files::workspace_fs;

pub mod budget;
pub mod history;
mod history_maintenance;
pub mod memory;
pub mod spill;

pub use history_maintenance::{
    CompactionEstimate, HistoryMaintainer, HistoryMaintenanceContext, HistoryMaintenanceOutcome,
    HistoryMaintenanceTrigger, SummaryCall,
};
pub use memory::{
    quote_around, tidy_title, MemoryError, Quote, SessionLayout, SessionMemory, SessionMeta,
    TraceEntry, TraceFile, TraceLine, TranscriptHit, SEARCH_SCOPE, TITLE_MAX_CHARS, TRACE_VERSION,
};
