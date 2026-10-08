//! The thread helper, and the keyring doubles that wait or blow up: the tests of
//! everything that must not run on the event loop use them.
//!
//! The tests run on a one-thread runtime, so a call made on the loop itself could
//! never be released: it would sit in the store until the store's own deadline
//! and fail the test.

use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use agent::credentials::{CredentialError, CredentialStore, MemoryStore, SecretString};

use super::*;

/// Longer than any loaded run needs, short enough to end a test that hangs.
pub(crate) const WAIT: Duration = Duration::from_secs(10);

/// The call of a [`BlockingStore`] that waits.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Waits {
    Get,
    Set,
    Delete,
}

/// A keyring whose `get`, `set` or `delete` waits to be released, saying when it
/// was reached. It holds what [`MemoryStore`] would.
pub(crate) struct BlockingStore {
    waits: Waits,
    pub(crate) inner: MemoryStore,
    entered: Mutex<std_mpsc::Sender<()>>,
    release: Mutex<std_mpsc::Receiver<()>>,
}

/// The test's end of a [`BlockingStore`].
pub(crate) struct Gate {
    entered: std_mpsc::Receiver<()>,
    release: std_mpsc::Sender<()>,
}

impl BlockingStore {
    pub(crate) fn new() -> (Self, Gate) {
        Self::waiting(Waits::Set)
    }

    pub(crate) fn waiting(waits: Waits) -> (Self, Gate) {
        let (entered_tx, entered) = std_mpsc::channel();
        let (release, release_rx) = std_mpsc::channel();
        let store = Self {
            waits,
            inner: MemoryStore::new(),
            entered: Mutex::new(entered_tx),
            release: Mutex::new(release_rx),
        };
        (store, Gate { entered, release })
    }

    /// Say the call was reached and wait to be let go. Whether it was.
    fn wait(&self, call: Waits) -> bool {
        if self.waits != call {
            return true;
        }
        let _ = self
            .entered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(());
        self.release
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .recv_timeout(WAIT)
            .is_ok()
    }
}

impl Gate {
    /// Wait until the store's call has been made.
    pub(crate) fn reached(&self) {
        self.entered
            .recv_timeout(WAIT)
            .expect("the call reached the keyring");
    }

    /// Let one waiting call go (or the next one, when none waits yet).
    pub(crate) fn release(&self) {
        self.release.send(()).expect("the store waits");
    }
}

fn never_released() -> CredentialError {
    CredentialError::Backend("the test never released the keyring".to_string())
}

impl CredentialStore for BlockingStore {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        if !self.wait(Waits::Get) {
            return Err(never_released());
        }
        self.inner.get(account)
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        if !self.wait(Waits::Set) {
            return Err(never_released());
        }
        self.inner.set(account, secret)
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        if !self.wait(Waits::Delete) {
            return Err(never_released());
        }
        self.inner.delete(account)
    }

    fn is_available(&self) -> bool {
        true
    }
}

#[tokio::test]
async fn work_runs_on_a_thread_of_its_own_and_answers() {
    let here = std::thread::current().id();
    let answered = on_thread("lulu-test-answer", || std::thread::current().id()).await;
    assert!(answered.is_ok_and(|there| there != here));
}

/// A panic is an answer, not a hang; and the thread runs the work inside a
/// catch, so a terminal's panic hook (which asks `agent::panics`) leaves its
/// terminal alone. The work records the verdict itself: no test swaps the
/// process-wide hook.
#[tokio::test]
async fn a_panic_is_an_answer_and_a_handled_one() {
    let handled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let record = Arc::clone(&handled);
    let answered = on_thread("lulu-test-panic", move || -> u8 {
        record.store(
            agent::panics::is_handled(),
            std::sync::atomic::Ordering::SeqCst,
        );
        panic!("off-loop-panic-marker-31c9")
    })
    .await;
    assert_eq!(answered, Err(Unanswered::Panicked));
    assert!(
        handled.load(std::sync::atomic::Ordering::SeqCst),
        "the work ran inside a catch"
    );
}
