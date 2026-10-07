//! Each conversation's live settings, as the agent confirmed them: its
//! permission mode, its reasoning effort and thinking switch, and its
//! convention profile.
//!
//! All are live settings the agent keeps per session. ACP mirrors them per
//! conversation id so the mode picker, the effort and profile selectors,
//! `/permissions`, `/effort`, `/thinking` and `/profile` report what the agent applies.
//! A conversation missing here runs at the configured defaults. A session
//! boundary for one conversation (a load, a reset, a `/clear`) drops that
//! conversation's settings only: every other open thread keeps its own, as
//! the agent's does.
//!
//! Two paths confirm a mode change: the agent's reply to `SetSessionSetting`
//! and the `SessionSettingChanged` event the router receives. A change and a
//! boundary for the same conversation never overlap: each holds that
//! conversation's [`SessionSettings::order`] lock from sending its op until
//! its reply is recorded, so the agent applies them in the order recorded
//! here, even when it defers the boundary behind work in flight. The router
//! lags the replies, so it counts the mode events it sees per conversation
//! and skips one that a later change or a boundary already superseded. An
//! effort change is recorded from the reply alone, under the provider it was
//! made for: the agent keeps one level per provider, and its event does not
//! name the provider, and a thinking change the same. A profile change is
//! recorded from the reply alone too.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use agent::config::Profile;
use agent::ProviderName;
use capability_permission::Mode;

/// One conversation's settings and the counts that order the two sources
/// of its mode.
#[derive(Default)]
struct Entry {
    /// The mode it chose, or `None` for the configured default.
    mode: Option<Mode>,
    /// The effort it chose, per provider; a provider missing here runs at
    /// the configured default.
    efforts: HashMap<ProviderName, String>,
    /// The thinking state (`on` or `off`) it chose, per provider; a provider
    /// missing here runs at the configured default.
    thinkings: HashMap<ProviderName, String>,
    /// The profile it chose, or `None` for the configured default.
    profile: Option<Profile>,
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

/// The live settings of every conversation, shared by the ACP state and the
/// event router. Cheap to clone; clones share the map.
#[derive(Clone, Default)]
pub(crate) struct SessionSettings {
    inner: Arc<Mutex<HashMap<String, Entry>>>,
}

impl SessionSettings {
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

    /// The effort `conversation` chose for `provider`, or `None` when it runs
    /// at the default.
    pub(crate) fn effort(&self, conversation: &str, provider: &ProviderName) -> Option<String> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(conversation)
            .and_then(|entry| entry.efforts.get(provider).cloned())
    }

    /// The agent accepted `level` as `conversation`'s effort for `provider`.
    /// Call with its order lock held.
    pub(crate) fn effort_answered(&self, conversation: &str, provider: &ProviderName, level: &str) {
        self.with(conversation, |entry| {
            entry.efforts.insert(provider.clone(), level.to_string());
        });
    }

    /// The thinking state `conversation` chose for `provider`, or `None` when
    /// it runs at the default.
    pub(crate) fn thinking(&self, conversation: &str, provider: &ProviderName) -> Option<String> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(conversation)
            .and_then(|entry| entry.thinkings.get(provider).cloned())
    }

    /// The agent accepted `state` as `conversation`'s thinking for
    /// `provider`. Call with its order lock held.
    pub(crate) fn thinking_answered(
        &self,
        conversation: &str,
        provider: &ProviderName,
        state: &str,
    ) {
        self.with(conversation, |entry| {
            entry.thinkings.insert(provider.clone(), state.to_string());
        });
    }

    /// The profile `conversation` chose, or `None` when it runs at the
    /// default.
    pub(crate) fn profile(&self, conversation: &str) -> Option<Profile> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(conversation)
            .and_then(|entry| entry.profile)
    }

    /// The agent accepted `profile` as `conversation`'s. Call with its order
    /// lock held.
    pub(crate) fn profile_answered(&self, conversation: &str, profile: Profile) {
        self.with(conversation, |entry| entry.profile = Some(profile));
    }

    /// The agent ran a session boundary for `conversation`: it is back at
    /// the configured defaults, and events for changes issued before it are
    /// stale. Call with its order lock held.
    pub(crate) fn boundary(&self, conversation: &str) {
        self.with(conversation, |entry| {
            entry.mode = None;
            entry.efforts.clear();
            entry.thinkings.clear();
            entry.profile = None;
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
        let modes = SessionSettings::default();
        for (conversation, mode) in [("a", Mode::Default), ("b", Mode::Bypass)] {
            modes.issue(conversation);
            modes.answered(conversation, Some(mode));
        }
        modes.boundary("b");
        assert_eq!(modes.get("a"), Some(Mode::Default));
        assert_eq!(modes.get("b"), None);
    }

    #[test]
    fn effort_is_per_conversation_and_provider_and_a_boundary_drops_it() {
        let settings = SessionSettings::default();
        settings.effort_answered("a", &ProviderName::openai(), "high");
        settings.effort_answered("b", &ProviderName::openai(), "none");
        assert_eq!(
            settings.effort("a", &ProviderName::openai()).as_deref(),
            Some("high")
        );
        assert_eq!(settings.effort("a", &ProviderName::anthropic()), None);
        settings.boundary("a");
        assert_eq!(settings.effort("a", &ProviderName::openai()), None);
        assert_eq!(
            settings.effort("b", &ProviderName::openai()).as_deref(),
            Some("none")
        );
    }

    #[test]
    fn thinking_is_per_conversation_and_provider_and_a_boundary_drops_it() {
        let settings = SessionSettings::default();
        settings.thinking_answered("a", &ProviderName::openai(), "off");
        settings.thinking_answered("b", &ProviderName::openai(), "on");
        assert_eq!(
            settings.thinking("a", &ProviderName::openai()).as_deref(),
            Some("off")
        );
        assert_eq!(settings.thinking("a", &ProviderName::anthropic()), None);
        settings.boundary("a");
        assert_eq!(settings.thinking("a", &ProviderName::openai()), None);
        assert_eq!(
            settings.thinking("b", &ProviderName::openai()).as_deref(),
            Some("on")
        );
    }

    #[test]
    fn the_profile_is_per_conversation_and_a_boundary_drops_it() {
        let settings = SessionSettings::default();
        settings.profile_answered("a", Profile::Claude);
        settings.profile_answered("b", Profile::Agents);
        assert_eq!(settings.profile("a"), Some(Profile::Claude));
        assert_eq!(settings.profile("c"), None);
        settings.boundary("a");
        assert_eq!(settings.profile("a"), None);
        assert_eq!(settings.profile("b"), Some(Profile::Agents));
    }

    #[test]
    fn an_event_from_before_the_boundary_is_ignored() {
        let modes = SessionSettings::default();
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
        let modes = SessionSettings::default();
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
        let modes = SessionSettings::default();
        modes.issue("a");
        modes.answered("a", None);
        assert_eq!(modes.get("a"), None);
        modes.routed("a", Mode::Auto);
        assert_eq!(modes.get("a"), Some(Mode::Auto));
    }
}
