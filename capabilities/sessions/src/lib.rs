//! File backend for the memory capability's transcripts: one owner-only JSON
//! file per session in the directory the store is given (lulu's is
//! `~/.lulu/sessions`).
//!
//! Only `capability-memory` depends on this crate. Session identity, the
//! workspace-local layout (spills, artifacts, events journal), and deleting a
//! session's every trace all belong to that capability.

pub mod store;

pub use store::{
    RemovedTranscript, SessionClaim, SessionError, SessionStore, TRACE_MAX_BYTES, TRACE_MAX_TURNS,
};
