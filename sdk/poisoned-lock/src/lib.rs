//! A poisoned lock, taken back: `RecoverPoisonedLock`, the one helper for
//! it. A leaf crate, so every crate that holds a lock can name it, the ones
//! below `session-state` (`credential-store`) too; `session-state`
//! re-exports it, and so `capabilities_core::RecoverPoisonedLock` holds.

mod recover;

pub use recover::RecoverPoisonedLock;
