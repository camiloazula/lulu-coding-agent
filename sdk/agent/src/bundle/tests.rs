//! Tests of `build_bundle` and `AgentBundle`, one file per topic.

#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;

use super::build::{
    ensure_singleton_resource, ensure_tool_metadata, ensure_unique_tool_names,
    find_tool_name_collision, withheld_by_ownership,
};
use capabilities_core::{
    AstSearchRequest, CanonicalTool, Capability, CapabilityResources, CodeIntelligence,
    DetectLanguagesRequest, HistoryMaintenanceContext, HistoryMaintenanceOutcome, Provided,
    RepoMapRequest, WorkspaceDirs,
};
use providers::resolve_model;
use std::collections::BTreeSet;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};

mod collisions;
mod rebuild;
mod resources;
mod revert;
mod session_state;
mod shell;
