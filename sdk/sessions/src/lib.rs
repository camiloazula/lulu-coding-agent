//! File backend for the memory capability's sessions: one owner-only,
//! append-only log per session, `<id>.jsonl`, in the directory the store is
//! given (lulu's is `~/.lulu/sessions`), with its writer lock `<id>.lock` and
//! its trace record `<id>.trace` beside it, and `index.sqlite`, the index a
//! list reads, rebuilt from the logs whenever it is behind or unusable.
//!
//! Only `capability-memory` depends on this crate. Session identity, which
//! writer locks are held, the workspace-local layout (spills, artifacts,
//! events journal), and deleting a session's every trace all belong to that
//! capability.

pub mod store;

pub use store::{
    LogTip, RemovedTranscript, SessionError, SessionLock, SessionStore, ToSave, TRACE_MAX_BYTES,
    TRACE_MAX_TURNS,
};
