//! Each conversation's permission mode, as the agent confirmed it.
//!
//! The mode is a live setting the agent keeps per session. ACP mirrors it
//! per conversation id so the mode picker and `/permissions` report what
//! the agent applies. A conversation missing here runs at the configured
//! default. A session boundary for one conversation (a load, a reset, a
//! `/clear`) drops that conversation's mode only: every other open thread
//! keeps its own, as the agent's does.
//!
//! Two paths confirm a change: the agent's reply to `SetSessionSetting` and
//! the `SessionSettingChanged` event the router receives. A change and a
//! boundary for the same conversation never overlap: each holds that
//! conversation's [`SessionModes::order`] lock from sending its op until
//! its reply is recorded, so the agent applies them in the order recorded
//! here, even when it defers the boundary behind work in flight. The router
//! lags the replies, so it counts the events it sees per conversation and
//! skips one that a later change or a boundary already superseded.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use capability_permission::Mode;

/// One conversation's mode and the counts that order its two sources.
#[derive(Default)]
struct Entry {
    /// The mode it chose, or `None` for the configured default.
    mode: Option<Mode>,
    /// Changes sent to the agent and not rejected: each one emits one
    /// `SessionSettingChanged`.
    issued: u64,
    /// `SessionSettingChanged` events the router has seen.
    routed: u64,
    /// `issued` at the latest boundary: events up to it predate it.
    boundary: u64,
    /// Held from sending a change or a boundary until its reply is recorded.
    order: Arc<tokio::sync::Mutex<()>>,
}

/// The permission mode of every conversation, shared by the ACP state and
/// the event router. Cheap to clone; clones share the map.
#[derive(Clone, Default)]
pub(crate) struct SessionModes {
    inner: Arc<Mutex<HashMap<String, Entry>>>,
}

impl SessionModes {
    fn with<R>(&self, conversation: &str, f: impl FnOnce(&mut Entry) -> R) -> R {
        let mut map = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        f(map.entry(conversation.to_string()).or_default())
    }

    /// The mode `conversation` chose, or `None` when it runs at the default.
    pub(crate) fn get(&self, conversation: &str) -> Option<Mode> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(conversation)
            .and_then(|entry| entry.mode)
    }

    /// The lock a change or a boundary for `conversation` holds from sending
    /// its op until its reply is recorded.
    pub(crate) fn order(&self, conversation: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.with(conversation, |entry| entry.order.clone())
    }

    /// A change is about to be sent for `conversation`. Call with its order
    /// lock held.
    pub(crate) fn issue(&self, conversation: &str) {
        self.with(conversation, |entry| entry.issued += 1);
    }

    /// The agent answered the change last issued for `conversation`: with
    /// its mode, or `None` when it rejected it (and emitted no event). Call
    /// with its order lock held.
    pub(crate) fn answered(&self, conversation: &str, mode: Option<Mode>) {
        self.with(conversation, |entry| match mode {
            Some(mode) => entry.mode = Some(mode),
            None => entry.issued = entry.issued.saturating_sub(1),
        });
    }

    /// The agent ran a session boundary for `conversation`: it is back at
    /// the configured default, and events for changes issued before it are
    /// stale. Call with its order lock held.
    pub(crate) fn boundary(&self, conversation: &str) {
        self.with(conversation, |entry| {
            entry.mode = None;
            entry.boundary = entry.issued;
        });
    }

    /// The router saw `SessionSettingChanged` for `conversation`. It is
    /// applied unless the agent emitted it before the latest boundary, or a
    /// later change was already issued (its reply records the newer mode).
    pub(crate) fn routed(&self, conversation: &str, mode: Mode) {
        self.with(conversation, |entry| {
            entry.routed += 1;
            if entry.routed > entry.boundary && entry.routed >= entry.issued {
                entry.mode = Some(mode);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_boundary_drops_one_conversation_and_keeps_the_others() {
        let modes = SessionModes::default();
        for (conversation, mode) in [("a", Mode::Default), ("b", Mode::Bypass)] {
            modes.issue(conversation);
            modes.answered(conversation, Some(mode));
        }
        modes.boundary("b");
        assert_eq!(modes.get("a"), Some(Mode::Default));
        assert_eq!(modes.get("b"), None);
    }

    #[test]
    fn an_event_from_before_the_boundary_is_ignored() {
        let modes = SessionModes::default();
        modes.issue("a");
        modes.answered("a", Some(Mode::Bypass));
        modes.boundary("a");
        // The router catches up with the change the boundary undid.
        modes.routed("a", Mode::Bypass);
        assert_eq!(modes.get("a"), None);
        // A change after the boundary is applied, whichever source is first.
        modes.issue("a");
        modes.routed("a", Mode::Auto);
        assert_eq!(modes.get("a"), Some(Mode::Auto));
        modes.answered("a", Some(Mode::Auto));
        assert_eq!(modes.get("a"), Some(Mode::Auto));
    }

    #[test]
    fn a_late_event_never_undoes_a_newer_reply() {
        let modes = SessionModes::default();
        for mode in [Mode::Bypass, Mode::Default] {
            modes.issue("a");
            modes.answered("a", Some(mode));
        }
        modes.routed("a", Mode::Bypass);
        assert_eq!(modes.get("a"), Some(Mode::Default));
        modes.routed("a", Mode::Default);
        assert_eq!(modes.get("a"), Some(Mode::Default));
    }

    #[test]
    fn a_rejected_change_expects_no_event_and_an_unasked_one_applies() {
        let modes = SessionModes::default();
        modes.issue("a");
        modes.answered("a", None);
        assert_eq!(modes.get("a"), None);
        modes.routed("a", Mode::Auto);
        assert_eq!(modes.get("a"), Some(Mode::Auto));
    }
}
