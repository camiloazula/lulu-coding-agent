//! Per-session capability state, keyed by session id.
//!
//! A frontend names the session on every operation; the bundle hands each
//! turn and out-of-turn hook the [`SessionState`] for that id, so no host has
//! to hold one. The registry survives bundle rebuilds (a model or config
//! switch keeps a session's state). A boundary for one session drops that
//! session's state only; `NewSession` drops every session's.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use capabilities_core::jobs::EndedWithRun;
use capabilities_core::plugin_wire::SessionSource;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{LiveSetting, SessionState};

use crate::AgentBundle;

/// Shared map from session id to that session's capability state. Cheap to
/// clone; clones share the map.
#[derive(Clone, Default)]
pub struct SessionStates {
    inner: Arc<Mutex<HashMap<String, SessionState>>>,
}

impl SessionStates {
    /// The state for `session_id`, created empty on first use.
    #[must_use]
    pub fn get(&self, session_id: &str) -> SessionState {
        self.inner
            .lock()
            .recover_poisoned()
            .entry(session_id.to_string())
            .or_default()
            .clone()
    }

    /// Kill every session's background job, with everything it started: a
    /// session that ends takes its job with it. No wait: each is killed as
    /// the call returns, and a process that outlives the kill is the
    /// system's to reap.
    pub fn end_jobs(&self) {
        for state in self.inner.lock().recover_poisoned().values() {
            end_jobs_of(state);
        }
    }

    /// Kill `session_id`'s background job, if it has one.
    pub fn end_jobs_of(&self, session_id: &str) {
        let state = self
            .inner
            .lock()
            .recover_poisoned()
            .get(session_id)
            .cloned();
        if let Some(state) = state {
            end_jobs_of(&state);
        }
    }

    /// End the background job `run_id` started in `session_id` (or a run of
    /// the unfinished turn it resumes), with its whole process group: a run
    /// the user stopped takes its job with it
    /// ([`capabilities_core::jobs::JobBoard::end_run`]). No wait.
    pub fn end_jobs_of_run(&self, session_id: &str, run_id: &str) -> Vec<EndedWithRun> {
        let state = self
            .inner
            .lock()
            .recover_poisoned()
            .get(session_id)
            .cloned();
        state.map_or_else(Vec::new, |state| end_run_jobs(&state, run_id))
    }

    /// Drop every session's state, so absent state means default again.
    pub fn clear(&self) {
        self.inner.lock().recover_poisoned().clear();
    }

    /// Drop `session_id`'s state only; every other session keeps its own.
    pub fn remove(&self, session_id: &str) {
        self.inner.lock().recover_poisoned().remove(session_id);
    }

    /// In every session's state, move the live settings kept under each `(old,
    /// new)` at once (see [`SessionState::move_live_settings`]).
    pub(crate) fn move_live_settings(&self, moves: &[(String, String)]) {
        for state in self.inner.lock().recover_poisoned().values() {
            state.move_live_settings(moves);
        }
    }

    /// In every session's state, forget the live setting kept under `key` (see
    /// [`SessionState::forget_live_setting`]).
    pub(crate) fn forget_live_setting(&self, key: &str) {
        for state in self.inner.lock().recover_poisoned().values() {
            state.forget_live_setting(key);
        }
    }

    /// In every session that has not chosen its own value of one of
    /// `settings`, record that setting's default as its value, so a later
    /// change of the default leaves the session where it is. Returns each
    /// session and setting it recorded.
    pub(crate) fn keep_unchosen(&self, settings: &[LiveSetting]) -> Vec<(String, LiveSetting)> {
        let mut kept = Vec::new();
        for (session_id, state) in self.inner.lock().recover_poisoned().iter() {
            for setting in settings {
                if state.live_setting(&setting.key).is_none() {
                    state.set_live_setting(&setting.key, setting.default);
                    kept.push((session_id.clone(), setting.clone()));
                }
            }
        }
        kept
    }

    /// Whether state is registered under `session_id`, without creating it.
    #[cfg(test)]
    pub(crate) fn contains(&self, session_id: &str) -> bool {
        self.inner
            .lock()
            .recover_poisoned()
            .contains_key(session_id)
    }
}

/// The session boundary and the jobs a session's runs started: what the
/// bundle does with the per-session state it holds.
impl AgentBundle {
    /// Session boundary: every session's capability state is dropped, then
    /// every capability's `reset_session` runs, concurrent and bounded (see
    /// [`CapabilitySet::reset_session`]).
    pub async fn reset_session(&self) {
        self.session_states.end_jobs();
        self.session_states.clear();
        self.runner
            .capability_set()
            .reset_session(SessionSource::New)
            .await;
    }

    /// Session boundary for `session_id` alone: its capability state is
    /// dropped, so its live settings are back at their defaults, while every
    /// other session keeps its own; then every capability's `reset_session`
    /// runs, as in [`Self::reset_session`], told `source`: `Resume` when the
    /// boundary loads a saved session, `New` for every other.
    pub async fn reset_session_of(&self, session_id: &str, source: SessionSource) {
        self.session_states.end_jobs_of(session_id);
        self.session_states.remove(session_id);
        self.runner.capability_set().reset_session(source).await;
    }

    /// End the background job the run `run_id` started in `session_id`, or a
    /// run of the unfinished turn it resumes started, with its whole process
    /// group, and wait a moment for the group to be gone: a run the user
    /// stopped takes its job with it. Safe to call again.
    /// Returns the commands it ended.
    pub async fn end_run_jobs(&self, session_id: &str, run_id: &str) -> Vec<String> {
        let ended = self.session_states.end_jobs_of_run(session_id, run_id);
        for job in &ended {
            job.gone().await;
        }
        ended.into_iter().map(|job| job.command).collect()
    }

    /// Say that a person's deny, not a stop, ended the run `run_id`'s turn:
    /// [`Self::end_run_jobs`] of it ends nothing, and the turn's job stays
    /// for the next message ([`capabilities_core::jobs::JobBoard::note_denied`]).
    pub(crate) fn note_run_denied(&self, session_id: &str, run_id: &str) {
        capabilities_core::jobs::JobBoard::of(&self.session_states.get(session_id))
            .note_denied(run_id);
    }

    /// Say that the run `run_id` resumes the unfinished turn whose earlier
    /// runs are `earlier`: its stop ends their jobs too
    /// ([`capabilities_core::jobs::JobBoard::join_turn`]).
    pub(crate) fn join_turn_jobs(&self, session_id: &str, run_id: &str, earlier: &[String]) {
        capabilities_core::jobs::JobBoard::of(&self.session_states.get(session_id))
            .join_turn(run_id, earlier);
    }

    /// Say that `session_id` runs one prompt and the process ends with it:
    /// see [`crate::AgentOp::OneShot`].
    pub fn mark_one_shot(&self, session_id: &str) {
        capabilities_core::jobs::JobBoard::of(&self.session_states.get(session_id)).set_one_shot();
    }

    /// The per-session state registry, handed to a rebuild
    /// ([`BundleOptions::existing_capabilities`](crate::BundleOptions::existing_capabilities)) so a model or config
    /// switch keeps every session's state.
    #[must_use]
    pub fn session_states(&self) -> SessionStates {
        self.session_states.clone()
    }
}

/// End the job `run_id` (or a run of the turn it resumes) started in the
/// session `state` belongs to, and say
/// what ended ([`capabilities_core::jobs::JobBoard::end_run`]).
pub(crate) fn end_run_jobs(state: &SessionState, run_id: &str) -> Vec<EndedWithRun> {
    capabilities_core::jobs::JobBoard::existing(state)
        .map_or_else(Vec::new, |board| board.end_run(run_id))
}

fn end_jobs_of(state: &SessionState) {
    if let Some(board) = capabilities_core::jobs::JobBoard::existing(state) {
        board.kill_now();
    }
}

#[cfg(test)]
mod tests;
