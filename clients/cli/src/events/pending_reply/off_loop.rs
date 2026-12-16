//! Blocking work on a thread of its own, answered as a message (§9.12).
//!
//! The OS keyring can wait as long as the person does (a Keychain prompt), and
//! the TUI's own reads of it (a key write, a config reload that hydrates keys)
//! must not hold the event loop for it. The thread is not Tokio's blocking pool:
//! the runtime waits for its running closures when it drops, so a prompt left
//! unanswered would hold the process open after quit.

use std::future::Future;

/// Why a thread gave no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unanswered {
    /// The work panicked (and was caught, so the program goes on).
    Panicked,
    /// The thread ended without answering.
    Gone,
    /// The thread could not be started.
    NotStarted(String),
}

/// What the work did, to follow its name: "the keyring call failed unexpectedly".
impl std::fmt::Display for Unanswered {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Panicked => formatter.write_str("failed unexpectedly"),
            Self::Gone => formatter.write_str("ended without an answer"),
            Self::NotStarted(why) => write!(formatter, "could not be started: {why}"),
        }
    }
}

/// Start `work` on a thread named `name` now, and give back what awaits its
/// answer. A panic in `work` is caught (it must still answer: a pending slot is
/// held until it does) and is no panic for the terminal's hook
/// ([`agent::panics`]).
pub(crate) fn on_thread<T: Send + 'static>(
    name: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> impl Future<Output = Result<T, Unanswered>> + Send + 'static {
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name(name.to_string())
        .spawn(move || {
            let result = agent::panics::catch(work).map_err(|_| Unanswered::Panicked);
            let _ = done_tx.send(result);
        });
    async move {
        match spawned {
            Ok(_) => done_rx.await.unwrap_or(Err(Unanswered::Gone)),
            Err(error) => Err(Unanswered::NotStarted(error.to_string())),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
