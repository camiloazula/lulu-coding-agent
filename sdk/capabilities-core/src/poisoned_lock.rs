//! A poisoned lock, taken back.
//!
//! A lock is poisoned when a thread panicked while holding its guard. That
//! says the holder failed, not that what the lock guards is wrong: lulu
//! catches a panic (a tool, a capability hook), reports it and goes on, so
//! poison is never an answer. A lock that refused every later caller would
//! turn one reported panic into a session that can do nothing more; a panic
//! elsewhere must not change what runs next.
//!
//! [`RecoverPoisonedLock::recover_poisoned`] is the one helper for that
//! decision (GUIDELINES.md, "One helper per decision"). A site that takes a
//! poisoned lock back by hand is counted by the `poison-recovery` ratchet.
//! Crates that don't depend on this one (`providers`, `credential-store`,
//! `telemetry`) keep their own and stay counted.

use std::sync::{LockResult, PoisonError};

/// The guard of a lock, poisoned or not.
pub trait RecoverPoisonedLock {
    /// What the lock hands out.
    type Guard;

    /// The guard, taken back from a poisoned lock as from a healthy one.
    fn recover_poisoned(self) -> Self::Guard;
}

impl<Guard> RecoverPoisonedLock for LockResult<Guard> {
    type Guard = Guard;

    fn recover_poisoned(self) -> Guard {
        self.unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::RecoverPoisonedLock;

    #[test]
    fn a_poisoned_lock_gives_back_its_data() {
        let shared = Arc::new(Mutex::new(7));
        let holder = Arc::clone(&shared);
        let joined = std::thread::spawn(move || {
            let mut guard = holder.lock().recover_poisoned();
            *guard = 8;
            std::panic::resume_unwind(Box::new("the holder fails"));
        })
        .join();
        assert!(joined.is_err(), "the holder panicked");
        assert!(shared.is_poisoned());
        assert_eq!(*shared.lock().recover_poisoned(), 8);
    }

    #[test]
    fn a_healthy_lock_gives_back_its_data() {
        let shared = Mutex::new(7);
        assert_eq!(*shared.lock().recover_poisoned(), 7);
    }
}
