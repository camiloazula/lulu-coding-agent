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
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{LiveSetting, SessionState};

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
mod tests {
    use super::*;

    #[test]
    fn one_id_shares_state_and_another_does_not() {
        let states = SessionStates::default();
        states.get("a").set("cap", "key", 1_u32);
        assert_eq!(*states.get("a").get::<u32>("cap", "key").unwrap(), 1);
        assert!(states.get("b").get::<u32>("cap", "key").is_none());
    }

    #[test]
    fn clones_share_the_map_and_clear_empties_it() {
        let states = SessionStates::default();
        let clone = states.clone();
        states.get("a").set("cap", "key", 1_u32);
        assert!(clone.get("a").get::<u32>("cap", "key").is_some());
        clone.clear();
        assert!(states.get("a").get::<u32>("cap", "key").is_none());
    }

    #[test]
    fn remove_drops_one_session_and_keeps_the_others() {
        let states = SessionStates::default();
        states.get("a").set("cap", "key", 1_u32);
        states.get("b").set("cap", "key", 2_u32);
        states.remove("a");
        assert!(states.get("a").get::<u32>("cap", "key").is_none());
        assert_eq!(*states.get("b").get::<u32>("cap", "key").unwrap(), 2);
    }

    /// A session that ends takes its background job, and what the job
    /// started, with it; another session's job runs on.
    #[tokio::test]
    async fn ending_a_sessions_jobs_kills_its_whole_process_group() {
        use capabilities_core::jobs::{JobBoard, JobOrigin, Run};
        use capabilities_core::process::{own_process_group, process_group_id};

        let start = |states: &SessionStates, id: &str| {
            let mut command = tokio::process::Command::new("sh");
            command
                .arg("-c")
                .arg("sleep 300 & sleep 300")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .kill_on_drop(true);
            own_process_group(&mut command);
            let child = command.spawn().expect("sh starts");
            let group = process_group_id(&child);
            let run = Run::spawn(child, group, None);
            JobBoard::of(&states.get(id))
                .register(&run, "sleep 300 & sleep 300", JobOrigin::Explicit, "run-1")
                .expect("no job yet");
            (run, group)
        };
        let states = SessionStates::default();
        let (gone, gone_group) = start(&states, "a");
        let (kept, kept_group) = start(&states, "b");

        states.end_jobs_of("a");
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !gone.is_done() {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "the killed job is over; its group holds:\n{}",
                members_of(gone_group)
            )
        });
        assert!(!kept.is_done());

        states.end_jobs();
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !kept.is_done() {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "the other job is over too; its group holds:\n{}",
                members_of(kept_group)
            )
        });
    }

    /// The rows `ps` gives for the processes of `group`, under its heading:
    /// a live `sleep` (the kill missed it) reads apart from a zombie (`Z`,
    /// killed and not reaped).
    fn members_of(group: Option<i32>) -> String {
        let Some(group) = group else {
            return "(no group)".to_owned();
        };
        let Ok(listed) = std::process::Command::new("ps")
            .args(["-axo", "pid,ppid,pgid,stat,command"])
            .output()
        else {
            return "(ps did not run)".to_owned();
        };
        let group = group.to_string();
        String::from_utf8_lossy(&listed.stdout)
            .lines()
            .enumerate()
            .filter(|(row, line)| *row == 0 || line.split_whitespace().nth(2) == Some(&group))
            .map(|(_, line)| line)
            .collect::<Vec<_>>()
            .join("\n")
    }
}
