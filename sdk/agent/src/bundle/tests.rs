//! Tests of `build_agent` and `AgentBundle`, one file per topic.

#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;

use capabilities_core::{
    AstSearchRequest, Capability, CodeIntelligence, DetectLanguagesRequest,
    HistoryMaintenanceContext, HistoryMaintenanceOutcome, RepoMapRequest,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex, PoisonError,
};

mod collisions;
mod rebuild;
mod revert;
mod session_state;
mod shell;
