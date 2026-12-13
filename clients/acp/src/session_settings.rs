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
//!
//! A third source is the agent's: when a new default reaches it, a session
//! that had not chosen keeps what it ran at (`SessionSettingKept`). That is
//! kept apart from the conversation's own choices and read after them, and
//! the agent's `SessionReset` for the conversation, which follows every
//! event it sent before the boundary, drops it again.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use agent::capabilities_core::RecoverPoisonedLock;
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
    /// What the agent kept for it when a new default reached it
    /// (`SessionSettingKept`), read after its own choices; dropped at its
    /// boundary, and again when the router sees the agent's `SessionReset`,
    /// so a kept value routed late never outlives the boundary.
    kept: Kept,
    /// Boundaries recorded here (from their replies) and the agent's
    /// `SessionReset`s the router has seen. While more were recorded than
    /// seen, a kept event the router delivers predates the boundary: the
    /// agent emits a reset after everything it sent before one.
    boundaries: u64,
    resets: u64,
    /// Held from sending a change or a boundary until its reply is recorded.
    order: Arc<tokio::sync::Mutex<()>>,
}

/// The values the agent kept for a conversation that had not chosen them.
#[derive(Default)]
struct Kept {
    mode: Option<Mode>,
    efforts: HashMap<ProviderName, String>,
    thinkings: HashMap<ProviderName, String>,
    profile: Option<Profile>,
}

/// The live settings of every conversation, shared by the ACP state and the
/// event router. Cheap to clone; clones share the map.
#[derive(Clone, Default)]
pub(crate) struct SessionSettings {
    inner: Arc<Mutex<HashMap<String, Entry>>>,
}

impl SessionSettings {
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn with<R>(&self, conversation: &str, f: impl FnOnce(&mut Entry) -> R) -> R {
        let mut map = self.inner.lock().recover_poisoned();
        f(map.entry(conversation.to_string()).or_default())
    }

    /// The mode `conversation` chose, or `None` when it runs at the default.
    pub(crate) fn get(&self, conversation: &str) -> Option<Mode> {
        self.inner
            .lock()
            .recover_poisoned()
            .get(conversation)
            .and_then(|entry| entry.mode.or(entry.kept.mode))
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
            .recover_poisoned()
            .get(conversation)
            .and_then(|entry| {
                entry
                    .efforts
                    .get(provider)
                    .or_else(|| entry.kept.efforts.get(provider))
                    .cloned()
            })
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
            .recover_poisoned()
            .get(conversation)
            .and_then(|entry| {
                entry
                    .thinkings
                    .get(provider)
                    .or_else(|| entry.kept.thinkings.get(provider))
                    .cloned()
            })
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
            .recover_poisoned()
            .get(conversation)
            .and_then(|entry| entry.profile.or(entry.kept.profile))
    }

    /// The agent accepted `profile` as `conversation`'s. Call with its order
    /// lock held.
    pub(crate) fn profile_answered(&self, conversation: &str, profile: Profile) {
        self.with(conversation, |entry| entry.profile = Some(profile));
    }

    /// The agent kept `value` as `conversation`'s `name` when a new default
    /// reached it (`AgentEvent::SessionSettingKept`): recorded where the
    /// conversation has no value of its own, as the agent did, and never
    /// counted as a change, since nothing here issued it. `provider` names
    /// the provider of an effort or a thinking switch.
    pub(crate) fn kept(
        &self,
        conversation: &str,
        name: &str,
        value: &str,
        provider: Option<&ProviderName>,
    ) {
        self.with(conversation, |entry| {
            if entry.resets < entry.boundaries {
                return;
            }
            let kept = &mut entry.kept;
            match (name, provider) {
                (capability_permission::MODE_SETTING, _) => {
                    kept.mode = Some(Mode::from_config_str(value));
                }
                (agent::PROFILE_SETTING, _) => kept.profile = Profile::parse(value),
                (agent::EFFORT_SETTING, Some(provider)) => {
                    kept.efforts.insert(provider.clone(), value.to_string());
                }
                (agent::THINKING_SETTING, Some(provider)) => {
                    kept.thinkings.insert(provider.clone(), value.to_string());
                }
                _ => {}
            }
        });
    }

    /// The router saw the agent's `SessionReset` for `conversation`: what
    /// was kept for it is gone. Its own choices stay, since one made after
    /// the boundary may already be recorded here.
    pub(crate) fn reset_routed(&self, conversation: &str) {
        self.with(conversation, |entry| {
            entry.resets += 1;
            entry.kept = Kept::default();
        });
    }

    /// The agent ran a session boundary for `conversation`: it is back at
    /// the configured defaults, and events for changes issued before it are
    /// stale. Call with its order lock held.
    pub(crate) fn boundary(&self, conversation: &str) {
        self.with(conversation, |entry| {
            entry.mode = None;
            entry.efforts.clear();
            entry.thinkings.clear();
            // What was kept predates the boundary, unless the agent's reset
            // was routed first: what came after it is for the new session.
            entry.boundaries += 1;
            if entry.resets < entry.boundaries {
                entry.kept = Kept::default();
            }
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
mod tests;
