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
//! poisoned lock back by hand is refused by the `poison-recovery` limit,
//! which reads every file but this one.

use std::sync::{LockResult, PoisonError, TryLockError, TryLockResult};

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

/// A `try_lock`: the guard when the lock was free or poisoned, `None` when
/// taking it would block.
impl<Guard> RecoverPoisonedLock for TryLockResult<Guard> {
    type Guard = Option<Guard>;

    fn recover_poisoned(self) -> Option<Guard> {
        match self {
            Ok(guard) => Some(guard),
            Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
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

    #[test]
    fn a_try_lock_gives_the_guard_unless_it_would_block() {
        let shared = Arc::new(Mutex::new(7));
        assert_eq!(shared.try_lock().recover_poisoned().as_deref(), Some(&7));
        let held = shared.lock().recover_poisoned();
        assert!(
            shared.try_lock().recover_poisoned().is_none(),
            "it would block"
        );
        drop(held);
        let holder = Arc::clone(&shared);
        let joined = std::thread::spawn(move || {
            let _held = holder.lock().recover_poisoned();
            std::panic::resume_unwind(Box::new("the holder fails"));
        })
        .join();
        assert!(joined.is_err(), "the holder panicked");
        assert!(shared.is_poisoned());
        assert_eq!(shared.try_lock().recover_poisoned().as_deref(), Some(&7));
    }
}
