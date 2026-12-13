//! What a capability says while one of its hooks is slow: a word for the live
//! area's phase, until the hook ends.
//!
//! A capability that runs a hook out of process (a plugin's) can take a while.
//! The run loop gives its [`CapabilityContext`](crate::CapabilityContext) a
//! [`HookStatus`], and the capability wraps the wait in [`HookStatus::running`]:
//! the word shows only if the hook is still running after
//! [`SHOW_AFTER`], and is taken back when the guard drops. The agent turns
//! this into `AgentEvent::HookRunning`, and `agent::turn` into the phase
//! every frontend shows; no frontend formats the word.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::mpsc;

use crate::RecoverPoisonedLock;

/// How long a hook runs before its word is shown.
pub const SHOW_AFTER: Duration = Duration::from_millis(300);

/// The longest word shown, in characters: the live line is one line.
const MAX_WORD_CHARS: usize = 60;

/// The sending end of the "a hook is running" word. `Some(word)` says a hook
/// is running and what to call it; `None` says it ended. Cheap to clone.
#[derive(Clone, Debug)]
pub struct HookStatus {
    words: mpsc::UnboundedSender<Option<String>>,
}

impl HookStatus {
    /// A status and the receiver the run loop forwards from. Unbounded, so a
    /// hook never waits on a slow frontend; at most two messages are sent per
    /// slow hook.
    #[must_use]
    pub fn channel() -> (Self, mpsc::UnboundedReceiver<Option<String>>) {
        let (words, receiver) = mpsc::unbounded_channel();
        (Self { words }, receiver)
    }

    /// Say `word` when the hook that starts now is still running after
    /// `after`, until the returned guard drops. A word is one line, cut at
    /// [`MAX_WORD_CHARS`].
    #[must_use]
    pub fn running_after(&self, word: &str, after: Duration) -> HookStatusGuard {
        let word = one_line(word);
        let shown = Arc::new(Mutex::new(Shown::Not));
        let task = {
            let (words, shown) = (self.words.clone(), Arc::clone(&shown));
            tokio::spawn(async move {
                tokio::time::sleep(after).await;
                // The word goes out under the lock the guard takes as it
                // drops, so its end can never be sent before it: on another
                // thread an abort does not stop a task between two lines.
                let mut shown = shown.lock().recover_poisoned();
                if *shown == Shown::Not {
                    *shown = Shown::Up;
                    let _ = words.send(Some(word));
                }
            })
        };
        HookStatusGuard {
            words: self.words.clone(),
            shown,
            task,
        }
    }

    /// [`Self::running_after`] the usual [`SHOW_AFTER`].
    #[must_use]
    pub fn running(&self, word: &str) -> HookStatusGuard {
        self.running_after(word, SHOW_AFTER)
    }
}

/// Keeps a slow hook's word up while it lives; dropping it ends the wait and
/// takes the word back if it was shown.
#[derive(Debug)]
pub struct HookStatusGuard {
    words: mpsc::UnboundedSender<Option<String>>,
    shown: Arc<Mutex<Shown>>,
    task: tokio::task::JoinHandle<()>,
}

/// Where a hook's word stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    /// Not shown yet: it may still be.
    Not,
    /// Shown: its end must be said.
    Up,
    /// The hook ended: nothing more is said.
    Over,
}

impl Drop for HookStatusGuard {
    fn drop(&mut self) {
        self.task.abort();
        let mut shown = self.shown.lock().recover_poisoned();
        if *shown == Shown::Up {
            let _ = self.words.send(None);
        }
        *shown = Shown::Over;
    }
}

/// `word` as one line: control characters become spaces, runs of spaces
/// collapse, and the rest is cut at [`MAX_WORD_CHARS`].
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn one_line(word: &str) -> String {
    let spaced: String = word
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let joined = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.chars().count() <= MAX_WORD_CHARS {
        return joined;
    }
    let mut cut: String = joined.chars().take(MAX_WORD_CHARS - 1).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a paused clock, so 200 ms against [`SHOW_AFTER`] is exact.
    #[tokio::test(start_paused = true)]
    async fn a_hook_that_ends_in_time_says_nothing() {
        let (status, mut words) = HookStatus::channel();
        let guard = status.running("Checking");
        tokio::time::sleep(Duration::from_millis(200)).await;
        drop(guard);
        tokio::time::sleep(SHOW_AFTER).await;
        assert!(words.try_recv().is_err());
    }

    /// On a paused clock: nothing before [`SHOW_AFTER`], the word at it.
    #[tokio::test(start_paused = true)]
    async fn a_slow_hook_says_its_word_and_takes_it_back() {
        let (status, mut words) = HookStatus::channel();
        let guard = status.running("Checking");
        tokio::time::sleep(SHOW_AFTER.saturating_sub(Duration::from_millis(1))).await;
        assert!(words.try_recv().is_err(), "not yet");
        assert_eq!(words.recv().await, Some(Some("Checking".to_owned())));
        drop(guard);
        assert_eq!(words.recv().await, Some(None));
    }

    #[test]
    fn a_word_is_one_short_line() {
        assert_eq!(one_line("a\n\tb   c\u{1b}[31m"), "a b c [31m");
        let long = "x".repeat(200);
        let word = one_line(&long);
        assert_eq!(word.chars().count(), MAX_WORD_CHARS);
        assert!(word.ends_with('…'));
    }
}
