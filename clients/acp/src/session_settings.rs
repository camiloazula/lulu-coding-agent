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
use agent::present;
use agent::{ModelRef, ProviderName, SessionSettingError};
use capability_permission::{Mode, PermissionConfigExt};

use crate::{AcpState, AgentOp, AskError};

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
    fn with<R>(&self, conversation: &str, edit: impl FnOnce(&mut Entry) -> R) -> R {
        let mut map = self.inner.lock().recover_poisoned();
        edit(map.entry(conversation.to_string()).or_default())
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

impl AcpState {
    /// The convention profile `conversation` uses: the one it chose this
    /// session, else the configured default.
    pub(super) fn session_profile(&self, conversation: &str) -> Profile {
        self.session_settings
            .profile(conversation)
            .unwrap_or_else(|| self.current_config().profile())
    }

    /// Switch `conversation`'s convention profile. The agent applies it at
    /// once, mid-turn included (the next model request reads that profile's
    /// instruction files and skills), and it is saved as the configured
    /// default ([`Self::save_default`]), so a new thread starts with it.
    pub(super) async fn apply_profile(
        &self,
        conversation: &str,
        profile: Profile,
    ) -> Result<(), AskError<SessionSettingError>> {
        self.switch_profile(conversation, profile).await?;
        self.save_default(conversation, |cfg| cfg.set_profile(profile))
            .await;
        Ok(())
    }

    /// [`Self::apply_profile`]'s switch of the session, under the thread's
    /// order lock, which is let go before the save.
    async fn switch_profile(
        &self,
        conversation: &str,
        profile: Profile,
    ) -> Result<(), AskError<SessionSettingError>> {
        let order = self.session_settings.order(conversation);
        let _order = order.lock().await;
        self.ask_for(|reply| AgentOp::SetSessionSetting {
            session_id: conversation.to_string(),
            name: agent::PROFILE_SETTING.to_string(),
            value: profile.as_str().to_string(),
            reply,
        })
        .await?;
        self.session_settings
            .profile_answered(conversation, profile);
        Ok(())
    }

    /// The permission mode `conversation` runs in: the one it chose this
    /// session, else the configured default.
    pub(super) fn session_mode(&self, conversation: &str) -> Mode {
        self.session_settings
            .get(conversation)
            .unwrap_or_else(|| self.current_config().default_permission_mode())
    }

    /// Run a session boundary for `conversation` alone: `boundary` sends the
    /// agent op and waits for its reply. On success the conversation is back
    /// at the configured default; every other conversation keeps its mode,
    /// as the agent's sessions do. No mode change for `conversation` can
    /// cross it (see [`crate::session_settings`]).
    pub(super) async fn session_boundary<T, E>(
        &self,
        conversation: &str,
        boundary: impl std::future::Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        let order = self.session_settings.order(conversation);
        let _order = order.lock().await;
        let done = boundary.await?;
        self.session_settings.boundary(conversation);
        Ok(done)
    }

    /// Switch `conversation`'s permission mode. The agent applies it at
    /// once, mid-turn included, and only then is it saved as the configured
    /// default ([`Self::save_default`]), so a new thread starts in it: the
    /// switch itself waits for nothing, and taking a runaway turn out of
    /// `bypass` never queues behind a model switch.
    pub(super) async fn apply_permission_mode(
        &self,
        conversation: &str,
        mode: Mode,
    ) -> Result<(), AskError<SessionSettingError>> {
        self.switch_permission_mode(conversation, mode).await?;
        self.save_default(conversation, |cfg| cfg.set_permission_mode(mode.as_str()))
            .await;
        Ok(())
    }

    /// [`Self::apply_permission_mode`]'s switch of the session, under the
    /// thread's order lock, which is let go before the save.
    async fn switch_permission_mode(
        &self,
        conversation: &str,
        mode: Mode,
    ) -> Result<(), AskError<SessionSettingError>> {
        let order = self.session_settings.order(conversation);
        let _order = order.lock().await;
        self.session_settings.issue(conversation);
        let answer = self
            .ask_for(|reply| AgentOp::SetSessionSetting {
                session_id: conversation.to_string(),
                name: capability_permission::MODE_SETTING.to_string(),
                value: mode.as_str().to_string(),
                reply,
            })
            .await;
        self.session_settings.answered(
            conversation,
            answer.as_deref().ok().map(Mode::from_config_str),
        );
        answer.map(drop)
    }

    /// The reasoning effort `conversation` runs at for `provider`: the one it
    /// chose this session, else the configured default.
    pub(super) fn session_effort(&self, conversation: &str, provider: &ProviderName) -> String {
        self.session_settings
            .effort(conversation, provider)
            .unwrap_or_else(|| {
                agent::effort_setting(&self.current_config(), provider).map_or_else(
                    || agent::config::DEFAULT_EFFORT.to_string(),
                    |setting| setting.default.to_string(),
                )
            })
    }

    /// [`Self::session_effort`] as the active `model` takes it
    /// (`agent::effort_shown`): the level its request sends, so the editor's
    /// select never holds a value that is not one of its options.
    pub(super) fn shown_effort(&self, conversation: &str, model: &ModelRef) -> String {
        agent::effort_shown(
            &self.current_config(),
            model,
            &self.session_effort(conversation, &model.provider),
        )
    }

    /// Switch `conversation`'s reasoning effort for the active model's
    /// provider. The agent applies it at once, mid-turn included (the next
    /// model request carries it), and it is saved as that provider's
    /// configured default, so a new thread starts at it. Returns the provider
    /// and the level's canonical spelling, or why it was refused.
    ///
    /// Holds `settings` throughout: the valid levels and the provider the
    /// agent files the level under both follow the model, so a switch in
    /// flight lands first. Model changes take `settings` only after the
    /// prompt lock, so this waits for a rebuild, never for a turn.
    pub(super) async fn apply_effort(
        &self,
        conversation: &str,
        level: &str,
    ) -> Result<(ProviderName, String), EffortRefusal> {
        let _settings = self.config_files.settings.lock().await;
        let model = self.current_model().ok_or(EffortRefusal::NoModel)?;
        let provider = model.provider.clone();
        if let Some(reason) = agent::effort_unavailable(&self.current_config(), &model) {
            return Err(EffortRefusal::Unavailable(reason));
        }
        let levels = agent::effort_levels_for(&self.current_config(), &model);
        if !levels.iter().any(|valid| valid.eq_ignore_ascii_case(level)) {
            return Err(EffortRefusal::Unknown { provider, levels });
        }
        let order = self.session_settings.order(conversation);
        let in_order = order.lock().await;
        let level = self
            .ask_for(|reply| AgentOp::SetSessionSetting {
                session_id: conversation.to_string(),
                name: agent::EFFORT_SETTING.to_string(),
                value: level.to_string(),
                reply,
            })
            .await
            .map_err(EffortRefusal::Agent)?;
        self.session_settings
            .effort_answered(conversation, &provider, &level);
        drop(in_order);
        self.save_default_holding(conversation, |cfg| cfg.set_effort(&provider, &level))
            .await;
        Ok((provider, level))
    }

    /// Whether the active model's engine has an independent thinking switch
    /// its profile records: only then is there a thinking state to show.
    pub(super) fn has_thinking_switch(&self) -> bool {
        self.current_model().is_some_and(|model| {
            agent::model_facts::ModelFacts::has_thinking_switch(&model, &self.current_config())
        })
    }

    /// The thinking state (`on` or `off`) `conversation` runs at for
    /// `provider`: the one it chose this session, else the configured
    /// default. `None` where the engine has no independent switch.
    pub(super) fn session_thinking(
        &self,
        conversation: &str,
        provider: &ProviderName,
    ) -> Option<String> {
        if !self.has_thinking_switch() {
            return None;
        }
        self.session_settings
            .thinking(conversation, provider)
            .or_else(|| {
                agent::thinking_setting(&self.current_config(), provider)
                    .map(|setting| setting.default.to_string())
            })
    }

    /// The reasoning `conversation` runs at, in the words every frontend
    /// shows (`present::reasoning`); `None` with no model, or with neither
    /// setting (a provider with no effort levels and no switch).
    pub(super) fn reasoning_words(&self, conversation: &str) -> Option<String> {
        let model = self.current_model()?;
        // A provider with no effort levels shows only an effort the session
        // itself chose, never the default it does not run at.
        // An engine that ignores effort shows none at all.
        let config = self.current_config();
        let effort = if agent::effort_unavailable(&config, &model).is_some() {
            None
        } else if agent::effort_setting(&config, &model.provider).is_some() {
            Some(self.shown_effort(conversation, &model))
        } else {
            self.session_settings.effort(conversation, &model.provider)
        };
        let thinking = self.session_thinking(conversation, &model.provider);
        let words = present::reasoning(thinking.as_deref(), effort.as_deref());
        (!words.is_empty()).then_some(words)
    }

    /// Turn `conversation`'s thinking `on` or `off` for the active model's
    /// provider. The agent applies it at once, mid-turn included, and it is
    /// saved as that provider's configured default. Returns the provider it
    /// was filed under and the state's canonical spelling, or why it was
    /// refused. Holds `settings` throughout, as [`Self::apply_effort`] does.
    pub(super) async fn apply_thinking(
        &self,
        conversation: &str,
        state: &str,
    ) -> Result<(ProviderName, String), ThinkingRefusal> {
        let _settings = self.config_files.settings.lock().await;
        let provider = self
            .current_model()
            .ok_or(ThinkingRefusal::NoModel)?
            .provider;
        let state = ["on", "off"]
            .into_iter()
            .find(|valid| valid.eq_ignore_ascii_case(state))
            .ok_or(ThinkingRefusal::Unknown)?;
        // There is a switch only where the engine's profile records an off
        // switch; the agent refuses `off` elsewhere too, but this says why in
        // the words every frontend uses.
        if !self.has_thinking_switch() {
            return Err(ThinkingRefusal::Unsupported);
        }
        let order = self.session_settings.order(conversation);
        let in_order = order.lock().await;
        let state = self
            .ask_for(|reply| AgentOp::SetSessionSetting {
                session_id: conversation.to_string(),
                name: agent::THINKING_SETTING.to_string(),
                value: state.to_string(),
                reply,
            })
            .await
            .map_err(ThinkingRefusal::Agent)?;
        self.session_settings
            .thinking_answered(conversation, &provider, &state);
        drop(in_order);
        self.save_default_holding(conversation, |cfg| cfg.set_thinking(&provider, &state))
            .await;
        Ok((provider, state))
    }
}

/// Why [`AcpState::apply_thinking`] left the thinking state unchanged.
#[derive(Debug)]
pub(super) enum ThinkingRefusal {
    /// No model is assigned, so there is no engine to turn thinking off on.
    NoModel,
    /// The state is neither `on` nor `off`.
    Unknown,
    /// The engine has no independent thinking switch recorded.
    Unsupported,
    /// The agent is gone or rejected the state.
    Agent(AskError<SessionSettingError>),
}

/// Why [`AcpState::apply_effort`] left the effort unchanged.
#[derive(Debug)]
pub(super) enum EffortRefusal {
    /// No model is assigned, so no provider's levels apply.
    NoModel,
    /// The model has no effort to offer (`agent::effort_unavailable`): its
    /// engine or list says it takes none, or lulu cannot tell which it takes.
    Unavailable(agent::EffortUnavailable),
    /// `provider` does not accept the level; `levels` are the ones it does.
    Unknown {
        provider: ProviderName,
        levels: Vec<&'static str>,
    },
    /// The agent is gone or rejected the level.
    Agent(AskError<SessionSettingError>),
}
