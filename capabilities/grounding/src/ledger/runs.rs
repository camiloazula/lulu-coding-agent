//! What the turn ran: whether a command ran after the last change, the
//! failed check no check of its kind has passed since, the last check, and
//! the searches `| head` cut.

use super::{Observation, ShellEffect};

/// Whether the build/test call `obs` ran and failed: an exit other than 0, 126
/// and 127 (the last two never started it).
pub(crate) fn ran_and_failed(obs: &Observation) -> bool {
    matches!(obs.exit, Some(code) if code != 0 && code != 126 && code != 127)
}

/// A failed build/test command that no check of its kind has passed since.
#[derive(Clone, Debug)]
pub(crate) struct OutstandingFailure {
    /// The failed call: its command, exit code and diagnostic.
    pub(crate) observation: Observation,
    /// The runner phrases of its command ([`crate::claims::verify_hints`]) that no passing
    /// command has answered yet; the failure is cleared when none is left.
    hints: Vec<&'static str>,
    /// Whether the code changed after it (a `write` or `edit` that landed, a
    /// shell line that only writes or edits files).
    pub(crate) changed_since: bool,
}

/// What the turn ran, a part of the [`super::Ledger`].
#[derive(Default, Debug)]
pub(crate) struct Runs {
    /// The failed check that no check of its kind has passed since, if any.
    outstanding_failure: Option<OutstandingFailure>,
    /// Whether the turn changed the code: a `write` or `edit` that landed, or a
    /// shell line that only writes files ([`ShellEffect::Wrote`]).
    changed: bool,
    /// Whether a command ran after the last of those changes
    /// ([`ShellEffect::Ran`]). A change takes it back to `false`.
    ran_since_change: bool,
    /// The most recent bash call that looks like a build/test command —
    /// maintained incrementally instead of rescanned at finish time.
    last_verify: Option<Observation>,
    /// The names each search this turn cut with `| head` looked for
    /// ([`crate::cut_claims::cut_search_names`]).
    pub(crate) cut_searches: Vec<Vec<String>>,
}

impl Runs {
    /// Note what `observation` ran, and whether it `landed` a change (a
    /// `write` or `edit` that changed a file).
    pub(super) fn record(&mut self, observation: &Observation, landed: bool) {
        if landed || observation.effect == ShellEffect::Wrote {
            self.changed = true;
            self.ran_since_change = false;
            if let Some(failure) = &mut self.outstanding_failure {
                failure.changed_since = true;
            }
        } else if observation.effect == ShellEffect::Ran {
            self.ran_since_change = true;
        }
        let hints = observation.hints.clone();
        if !hints.is_empty() {
            if ran_and_failed(observation) {
                // The newest failure is the one to answer, with its own kinds.
                self.outstanding_failure = Some(OutstandingFailure {
                    observation: observation.clone(),
                    hints,
                    changed_since: false,
                });
            } else if observation.exit == Some(0) {
                // A pass answers the kinds of check it is, and no other.
                if let Some(failure) = &mut self.outstanding_failure {
                    failure.hints.retain(|hint| !hints.contains(hint));
                    if failure.hints.is_empty() {
                        self.outstanding_failure = None;
                    }
                }
            }
            self.last_verify = Some(observation.clone());
        }
    }

    /// Whether the turn changed the code and nothing has run since the last
    /// change: what the unrun-change check bounces a claim that it works for. A
    /// `bash` call that completed and gathered nothing is a run, whatever its
    /// exit code; a change is a `write` or `edit` that landed (an `UNCHANGED`
    /// one is not) or a shell line that only writes files.
    pub(crate) fn unchecked_change(&self) -> bool {
        self.changed && !self.ran_since_change
    }

    /// The failed build/test command that no check of its kind has passed
    /// since: the reward-hacking pressure under which editing a test file is
    /// suspect, and what a claim that it works is checked against. A new
    /// failure replaces it; a passing command takes away the kinds of check
    /// it is (`cargo build` passing leaves a failed `cargo test` standing).
    pub(crate) fn outstanding_failure(&self) -> Option<&OutstandingFailure> {
        self.outstanding_failure.as_ref()
    }

    /// The most recent `bash` call that looks like a build/test command — what
    /// the unverified-change rule grounds a "tests pass" claim against (most
    /// recent = the latest known verification state).
    pub(crate) fn last_verify(&self) -> Option<&Observation> {
        self.last_verify.as_ref()
    }
}
