//! The settings the TUI runs on (`ConfigState`), and the methods on `App`
//! that read and save them.
//!
//! The current session's reasoning: its effort and its thinking switch.
//!
//! Effort is a live setting the agent itself declares (`agent::EFFORT_SETTING`),
//! with one value per provider. The TUI asks for a change with
//! `AgentOp::SetSessionSetting`, applied at once (the next model request
//! carries it, mid-turn included), and shows what the agent confirms
//! (`SessionSettingChanged`); a session that chose nothing runs at the
//! configured default. A change is also saved as the default for that
//! provider, so a new session starts at it.
//!
//! The current session's permission mode.
//!
//! The mode is a live setting of the session, held by the agent. The TUI
//! asks for a change with `AgentOp::SetSessionSetting` and shows what the
//! agent confirms (`SessionSettingChanged`); a session that chose nothing
//! runs at the configured default. A change is also saved as the default
//! ([`App::save_permission_mode`]), so a new session starts in it.
//!
//! The current session's convention profile.
//!
//! The profile is a live setting the agent itself declares
//! (`agent::PROFILE_SETTING`). The TUI asks for a change with
//! `AgentOp::SetSessionSetting`, applied at once (the next model request
//! reads the new profile's instruction files and skills, mid-turn included),
//! and shows what the agent confirms (`SessionSettingChanged`); a session
//! that chose nothing uses the configured default. A change is also saved as
//! the default, so a new session starts with it.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use agent::config::Profile;
use agent::config_writer::ConfigWriter;
use agent::ProviderName;
use agent::{AgentOp, Config, SlashCommandSpec, EFFORT_SETTING, PROFILE_SETTING};
use capability_permission::{Mode, PermissionConfigExt, MODE_SETTING};
use tokio::sync::mpsc;

use crate::app::{App, CapabilityHandles};

/// Runtime settings and the agent-authoritative command/model catalog.
pub(crate) struct ConfigState {
    pub(crate) model: Option<agent::ModelRef>,
    pub(crate) config: Arc<Config>,
    pub(crate) global_config: Arc<Config>,
    /// Workspace roots owned by the active agent bundle. Frontend-only
    /// discovery (file mentions and the skills panel) must use this snapshot
    /// instead of process-global workspace state.
    pub(crate) workspace_dirs: Arc<[PathBuf]>,
    pub(crate) capabilities: CapabilityHandles,
    pub(crate) config_writer: ConfigWriter,
    pub(crate) slash_commands: Vec<SlashCommandSpec>,
    /// The stamp (modification time and inode) of the user-global config file
    /// as this process last saw it: the external-edit watcher reloads when the
    /// file has another.
    pub(crate) config_stamp: Option<agent::config::FileStamp>,
    /// A reload from disk is wanted whatever the stamp says: the one that was
    /// under way was dropped because this process saved meanwhile.
    pub(crate) config_reload_wanted: bool,
    /// The providers the config the agent runs on has: what the last config it
    /// accepted named. A provider in it that a later config lacks was deleted
    /// (or renamed by hand), and the agent forgets the session's levels for it.
    pub(crate) agent_providers: BTreeSet<ProviderName>,
    /// The permission mode the current session chose, as the agent confirmed
    /// it (`SessionSettingChanged`); `None` runs at the configured default.
    /// Reset at every session boundary, as the agent resets it.
    pub(crate) session_permission_mode: Option<Mode>,
    /// The reasoning effort the current session chose, per provider, as the
    /// agent confirmed it; a provider missing here runs at the configured
    /// default. Reset at every session boundary, as the agent resets it.
    pub(crate) session_effort: HashMap<ProviderName, String>,
    /// The thinking switch the current session chose, per provider, as the
    /// agent confirmed it; a provider missing here runs at the configured
    /// default. Reset at every session boundary, as the agent resets it.
    pub(crate) session_thinking: HashMap<ProviderName, String>,
    /// The convention profile the current session chose, as the agent
    /// confirmed it; `None` runs at the configured default. Reset at every
    /// session boundary, as the agent resets it.
    pub(crate) session_profile: Option<Profile>,
}

/// Why the mode was not saved as the default: a rebuild is in flight, and
/// the save waits for it. `waiting` names it, as the status line does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SaveWaits {
    pub(crate) waiting: &'static str,
}

impl App {
    /// The mode the current session runs in: its own choice, else the
    /// configured default.
    pub(crate) fn permission_mode(&self) -> Mode {
        self.session_value(MODE_SETTING, Mode::parse, || {
            self.settings.session_permission_mode
        })
        .unwrap_or_else(|| self.settings.config.default_permission_mode())
    }

    /// Ask the agent to switch the current session to `mode`. It applies at
    /// once, mid-turn included, from the next tool call; the status row
    /// follows when the agent confirms. Before the first turn the session id
    /// is reserved here, so the choice lands on the session that turn uses.
    /// Returns whether the agent accepted the request.
    pub(crate) async fn request_permission_mode(
        &mut self,
        op_tx: &mpsc::Sender<AgentOp>,
        mode: Mode,
    ) -> bool {
        let session_id = self.session_for_turn(op_tx).await;
        // The answer comes back as `SessionSettingChanged`; a valid `Mode`
        // is never rejected, so the reply itself is not awaited here.
        let (reply, _answer) = tokio::sync::oneshot::channel();
        op_tx
            .send(AgentOp::SetSessionSetting {
                session_id,
                name: MODE_SETTING.to_string(),
                value: mode.as_str().to_string(),
                reply,
            })
            .await
            .is_ok()
    }

    /// Make `mode` the configured default: write it to the global config and
    /// hand the agent the new config, so later sessions start in it. Saving
    /// rebuilds the agent, so it waits for a rebuild already in flight: then
    /// nothing is saved and the error names what it waits for. The session's
    /// own switch never waits (`request_permission_mode`): taking a runaway
    /// turn out of `bypass` must not queue behind anything.
    pub(crate) async fn save_permission_mode(
        &mut self,
        op_tx: &mpsc::Sender<AgentOp>,
        mode: Mode,
    ) -> Result<(), SaveWaits> {
        if let Some(waiting) = self.config_change_blocker() {
            return Err(SaveWaits { waiting });
        }
        self.persist_config("permission mode", |cfg| {
            cfg.set_permission_mode(mode.as_str());
        });
        self.refresh_agent_config(op_tx).await;
        Ok(())
    }

    /// `shift+tab`: the next mode in the cycle, for this session at once and
    /// saved as the default, so a new session starts in it. No transcript
    /// row per press: the status row shows the mode once the agent confirms
    /// it. The notice comes back only when the save has to wait for a rebuild
    /// in flight.
    pub(crate) async fn cycle_permission_mode(
        &mut self,
        op_tx: &mpsc::Sender<AgentOp>,
    ) -> Option<String> {
        let next = self.permission_mode().next();
        if !self.request_permission_mode(op_tx, next).await {
            return None;
        }
        let SaveWaits { waiting } = self.save_permission_mode(op_tx, next).await.err()?;
        Some(agent::present::for_this_session_only(
            agent::present::SessionSetting::Mode,
            next.as_str(),
            waiting,
        ))
    }

    /// Record a live-setting change the agent confirmed: the mode, the
    /// reasoning effort or the profile. Only the current session's are shown;
    /// other sessions' changes are not ours.
    pub(crate) fn session_setting_changed(&mut self, session_id: &str, name: &str, value: &str) {
        // The session a pending load switches to, named while no turn runs
        // (`session_for_turn`): kept for when it lands.
        let streaming = self.turn.is_streaming;
        if let Some(loading) = self
            .pending_reply
            .loading
            .as_mut()
            .filter(|loading| !streaming && loading.id == session_id)
        {
            loading.settings.push((name.to_string(), value.to_string()));
            return;
        }
        if self.session_id.as_deref() != Some(session_id) {
            return;
        }
        if name == MODE_SETTING {
            self.settings.session_permission_mode = Mode::parse(value);
        } else if name == EFFORT_SETTING {
            self.effort_changed(value);
        } else if name == agent::THINKING_SETTING {
            self.thinking_changed(value);
        } else if name == PROFILE_SETTING {
            self.settings.session_profile = Profile::parse(value);
        }
    }

    /// A session boundary: the agent dropped the session's settings, so the
    /// mode, the effort and the profile are the configured defaults again,
    /// and no problem waits on `enter`.
    pub(crate) fn reset_session_settings(&mut self) {
        self.settings.session_permission_mode = None;
        self.settings.session_effort.clear();
        self.settings.session_thinking.clear();
        self.settings.session_profile = None;
        // Another session's problem is not this one's to redo.
        self.turn.redo = None;
    }
}

impl App {
    /// The profile of the engine behind the selected model, the one the agent
    /// plans from (`ModelFacts::profile_of`): the gauge and the agent never
    /// read different ones.
    #[cfg(test)]
    pub(crate) fn engine_profile(&self) -> agent::model::EngineProfile {
        self.settings
            .model
            .as_ref()
            .map_or(agent::model::EngineProfile::UNKNOWN, |model| {
                agent::model_facts::ModelFacts::profile_of(model, &self.settings.config)
            })
    }

    /// The plan the gauge draws against a `window` the agent reported
    /// (`ModelFacts::gauge_plan`, which the app's meter reads too): the gauge's
    /// compaction point is where compaction fires.
    pub(crate) fn window_plan(
        &self,
        window: usize,
    ) -> agent::capabilities_core::budget::WindowPlan {
        agent::model_facts::ModelFacts::gauge_plan(
            self.settings.model.as_ref(),
            &self.settings.config,
            window,
        )
    }

    /// The selection rendered for display — `not set` when nothing is
    /// selected. Never parsed back; read `settings.model` for logic.
    pub(crate) fn model_label(&self) -> String {
        self.settings.model.as_ref().map_or_else(
            || crate::format::Unset::NotSet.render(),
            ToString::to_string,
        )
    }

    /// Apply a runtime settings mutation to both config views, then enqueue the
    /// GLOBAL doc for the single config writer. The merged runtime view stays
    /// current for the TUI/agent, but project-only keys are never persisted.
    pub(crate) fn persist_config(&mut self, _label: &str, mutate: impl Fn(&mut Config)) {
        let mut global = (*self.settings.global_config).clone();
        mutate(&mut global);
        let mut runtime = (*self.settings.config).clone();
        mutate(&mut runtime);

        self.settings.config_writer.save(global.clone());
        self.settings.global_config = Arc::new(global);
        self.settings.config = Arc::new(runtime);
        self.record_config_stamp();
    }

    /// Move the external-edit watcher's baseline past this process's own
    /// saves. Call this after any TUI-initiated writer enqueue so the run-loop's
    /// watcher (`maybe_reload_config`) doesn't see our own write and fire
    /// a redundant `ReloadConfig` on the next tick.
    ///
    /// The baseline takes the stamp (modification time and inode) our saves LEFT
    /// the file with, and only when they found it with the stamp the watcher
    /// last saw: if the file had another stamp when a save read it, another
    /// process wrote in between, and the baseline stays so the next tick reloads
    /// (a baseline read back from disk after the save would take that edit for
    /// ours for good, and the watcher does not run while a turn streams, so the
    /// edit could wait a whole session). A flush that wrote nothing (every panel
    /// key calls this) leaves the baseline alone for the same reason, and so does
    /// a save whose stamp could not be read: the baseline then stays the old one
    /// (the next tick may reload once for our own write, which costs nothing),
    /// never `None`, which the watcher takes for "not sampled yet" and seeds
    /// from the file as it is, an edit that went by included. The reload reads
    /// what the save merged over the edit; settings the edit changed that this
    /// save carried are still the save's (the writer's "Not guaranteed").
    pub(crate) fn record_config_stamp(&mut self) {
        match self.settings.config_writer.flush() {
            // The write is done: the live documents take what it put on disk.
            Ok(()) => self
                .settings
                .config_writer
                .settle_documents(&mut self.settings.global_config, &mut self.settings.config),
            Err(error) => {
                tracing::warn!(error = %error, "failed to flush config writer");
                self.settings
                    .config_writer
                    .abandon_claims(&mut self.settings.global_config, &mut self.settings.config);
            }
        }
        if let Some(writes) = self.settings.config_writer.take_writes() {
            self.settings.config_stamp = writes.baseline_after(self.settings.config_stamp);
        }
    }

    /// Persist the active model to `~/.lulu/config.yaml` and update the
    /// in-memory `config`. Slash `/model` and the model picker do a live
    /// agent swap; without writing it back, the choice is lost on the next
    /// launch — `build_bundle` reads `config.model`, and a missing model
    /// drops the agent onto the bare-model code path (wrong `base_url`, etc.).
    pub(crate) fn persist_model(&mut self, model: &agent::ModelRef) {
        let model = model.clone();
        self.persist_config("model selection", move |cfg| {
            cfg.model = Some(model.clone());
        });
    }
}

impl App {
    /// The effort the current session runs at for the selected model's
    /// provider: its own choice, else the configured default. `not set` with
    /// no model selected, since there is no provider whose level applies. It is
    /// the level the model takes (`agent::effort_shown`): one kept from another
    /// model of the provider shows as the nearest level this model's list has,
    /// which is what the request sends.
    pub(crate) fn effort_level(&self) -> String {
        let Some(model) = self.settings.model.as_ref() else {
            return crate::format::Unset::NotSet.render();
        };
        let level = self.chosen_effort(&model.provider).unwrap_or_else(|| {
            agent::effort_setting(&self.settings.config, &model.provider).map_or_else(
                || agent::config::DEFAULT_EFFORT.to_string(),
                |setting| setting.default.to_string(),
            )
        });
        agent::effort_shown(&self.settings.config, model, &level)
    }

    /// The effort this session chose for `provider`, if it did. A loading
    /// session's effort is for the selected provider: `/model` and a config
    /// reload wait while a load is pending.
    fn chosen_effort(&self, provider: &ProviderName) -> Option<String> {
        self.session_value(
            EFFORT_SETTING,
            |value| Some(value.to_string()),
            || self.settings.session_effort.get(provider).cloned(),
        )
    }

    /// Ask the agent to switch the current session's effort to `level`, a
    /// level of the selected provider. The status row follows when the agent
    /// confirms. Before the first turn the session id is reserved here, so
    /// the choice lands on the session that turn uses. Returns whether the
    /// agent accepted the request.
    pub(crate) async fn request_effort(
        &mut self,
        op_tx: &mpsc::Sender<AgentOp>,
        level: &str,
    ) -> bool {
        let session_id = self.session_for_turn(op_tx).await;
        // The answer comes back as `SessionSettingChanged`. Callers send only
        // while no rebuild is pending (`config_change_blocker`), so the agent
        // checks against the selected provider, never rejects a level of it,
        // and the reply is not awaited.
        let (reply, _answer) = tokio::sync::oneshot::channel();
        op_tx
            .send(AgentOp::SetSessionSetting {
                session_id,
                name: EFFORT_SETTING.to_string(),
                value: level.to_string(),
                reply,
            })
            .await
            .is_ok()
    }

    /// Make `level` the configured default effort for `provider`: write it
    /// to the global config and hand the agent the new config, so later
    /// sessions start at it.
    pub(crate) async fn save_effort(
        &mut self,
        op_tx: &mpsc::Sender<AgentOp>,
        provider: &ProviderName,
        level: &str,
    ) {
        self.persist_config("reasoning effort", |cfg| cfg.set_effort(provider, level));
        self.refresh_agent_config(op_tx).await;
    }

    /// Record the effort the agent confirmed for the current session, under
    /// the selected model's provider: the agent keeps one per provider.
    pub(super) fn effort_changed(&mut self, level: &str) {
        if let Some(provider) = self
            .settings
            .model
            .as_ref()
            .map(|model| model.provider.clone())
        {
            self.settings
                .session_effort
                .insert(provider, level.to_string());
        }
    }

    /// The agent has taken a config whose providers are `sent` (and the
    /// `renames` it named): the session's effort and thinking switch follow the
    /// renames and are forgotten for every provider its previous config had and
    /// this one has not, as the agent does with its own
    /// (`effort::removed_providers`), so a provider added or renamed later under
    /// such a name starts at the default. A rename whose new name is not in
    /// `sent` moved nothing.
    pub(crate) fn agent_adopted(
        &mut self,
        sent: BTreeSet<ProviderName>,
        renames: &[(ProviderName, ProviderName)],
    ) {
        let moved: Vec<_> = renames
            .iter()
            .filter(|(_, to)| sent.contains(to))
            .cloned()
            .collect();
        for gone in
            self.settings.agent_providers.iter().filter(|name| {
                !sent.contains(*name) && !moved.iter().any(|(from, _)| from == *name)
            })
        {
            self.settings.session_effort.remove(gone);
            self.settings.session_thinking.remove(gone);
        }
        self.rename_session_efforts(&moved);
        self.settings.agent_providers = sent;
    }

    /// Hand the agent the config as it is now, for a setting just saved (a new
    /// default effort, thinking, mode or profile): it rebuilds at the next idle
    /// boundary, and forgets what it does for a provider that config lacks.
    pub(crate) async fn refresh_agent_config(&mut self, op_tx: &mpsc::Sender<AgentOp>) {
        let sent = self.settings.config.providers.keys().cloned().collect();
        let _ = op_tx
            .send(AgentOp::RefreshConfig {
                cfg: (*self.settings.config).clone(),
                session_id: self.conversation_id(),
            })
            .await;
        self.agent_adopted(sent, &[]);
    }

    /// Providers the agent has renamed, `(from, to)`: the effort this session
    /// chose for `from` is now its effort for `to`, and none is left under
    /// `from`, as the agent moved its own copy (`move_session_reasoning`).
    pub(crate) fn rename_session_efforts(&mut self, renames: &[(ProviderName, ProviderName)]) {
        // All at once: a swap or a cycle of names loses no level.
        let efforts: Vec<_> = renames
            .iter()
            .filter_map(|(from, to)| Some((to, self.settings.session_effort.remove(from)?)))
            .collect();
        let thinking: Vec<_> = renames
            .iter()
            .filter_map(|(from, to)| Some((to, self.settings.session_thinking.remove(from)?)))
            .collect();
        for (to, level) in efforts {
            self.settings.session_effort.insert(to.clone(), level);
        }
        for (to, state) in thinking {
            self.settings.session_thinking.insert(to.clone(), state);
        }
    }
}

impl App {
    /// Whether the selected model's engine has an independent thinking
    /// switch (`agent::model_facts::ModelFacts::has_thinking_switch`): only
    /// then is there a `thinking` to show or set. False with no model.
    pub(crate) fn has_thinking_switch(&self) -> bool {
        self.settings.model.as_ref().is_some_and(|model| {
            agent::model_facts::ModelFacts::has_thinking_switch(model, &self.settings.config)
        })
    }

    /// Whether the current session runs with thinking `on` or `off` for the
    /// selected model's provider: its own choice, else the configured
    /// default. `None` where the engine has no independent switch, or with
    /// no model: there is no thinking to report there.
    pub(crate) fn thinking_state(&self) -> Option<String> {
        let provider = &self.settings.model.as_ref()?.provider;
        if !self.has_thinking_switch() {
            return None;
        }
        self.session_value(
            agent::THINKING_SETTING,
            |value| Some(value.to_string()),
            || self.settings.session_thinking.get(provider).cloned(),
        )
        .or_else(|| {
            agent::thinking_setting(&self.settings.config, provider)
                .map(|setting| setting.default.to_string())
        })
    }

    /// The reasoning the session runs at, in the long words
    /// (`agent::reasoning_shown`): `Thinking: on · Effort: low`,
    /// `Thinking: off`, or `Effort: low` where the engine has no switch;
    /// empty for a provider with no effort levels. Only tests read it: the
    /// TUI shows the brief form, and `/status` takes the long words from the
    /// SDK.
    #[cfg(test)]
    pub(crate) fn reasoning_words(&self) -> String {
        let (chosen_effort, chosen_thinking) = self.chosen_reasoning();
        agent::reasoning_shown(
            &self.settings.config,
            self.settings.model.as_ref(),
            chosen_effort.as_deref(),
            chosen_thinking.as_deref(),
        )
    }

    /// `agent::reasoning_shown`'s words in one or two words
    /// (`agent::reasoning_brief_shown`, the app's tray reads the same):
    /// `On`, `Off`, `Low`, `Not set`; empty for a provider with neither an
    /// effort nor a thinking switch. The status row shows it behind `✻`.
    pub(crate) fn reasoning_brief(&self) -> String {
        let (chosen_effort, chosen_thinking) = self.chosen_reasoning();
        agent::reasoning_brief_shown(
            &self.settings.config,
            self.settings.model.as_ref(),
            chosen_effort.as_deref(),
            chosen_thinking.as_deref(),
        )
    }

    /// The effort and the thinking state this session chose for the selected
    /// model's provider, if it did.
    fn chosen_reasoning(&self) -> (Option<String>, Option<String>) {
        let model = self.settings.model.as_ref();
        let effort = model.and_then(|model| self.chosen_effort(&model.provider));
        let thinking = model.and_then(|model| {
            self.session_value(
                agent::THINKING_SETTING,
                |value| Some(value.to_string()),
                || self.settings.session_thinking.get(&model.provider).cloned(),
            )
        });
        (effort, thinking)
    }

    /// Why the selected model's provider does not work, if the config says
    /// so (`agent::model_ops::provider_problem`: no protocol, no key to
    /// send). The status row marks that provider `!`. The model lists live
    /// in the `/model` sheet, so what a list says is not read here.
    pub(crate) fn provider_problem(&self) -> Option<agent::provider_ops::ProviderProblem> {
        let model = self.settings.model.as_ref()?;
        agent::model_ops::provider_problem(
            &model.provider,
            &self.settings.config,
            agent::present::ActionWords::Tui,
        )
    }

    /// Ask the agent to turn the current session's thinking `on` or `off`.
    /// Like [`Self::request_effort`]: the status row follows when the agent
    /// confirms, and the reply is not awaited (callers send only while no
    /// rebuild is pending). Returns whether the agent was reached.
    pub(crate) async fn request_thinking(
        &mut self,
        op_tx: &mpsc::Sender<AgentOp>,
        state: &str,
    ) -> bool {
        let session_id = self.session_for_turn(op_tx).await;
        let (reply, _answer) = tokio::sync::oneshot::channel();
        op_tx
            .send(AgentOp::SetSessionSetting {
                session_id,
                name: agent::THINKING_SETTING.to_string(),
                value: state.to_string(),
                reply,
            })
            .await
            .is_ok()
    }

    /// Make `state` (`on` or `off`) the configured default for `provider`:
    /// write it to the global config and hand the agent the new config.
    pub(crate) async fn save_thinking(
        &mut self,
        op_tx: &mpsc::Sender<AgentOp>,
        provider: &ProviderName,
        state: &str,
    ) {
        self.persist_config("thinking", |cfg| cfg.set_thinking(provider, state));
        let _ = op_tx
            .send(AgentOp::RefreshConfig {
                cfg: (*self.settings.config).clone(),
                session_id: self.conversation_id(),
            })
            .await;
    }

    /// Record the thinking state the agent confirmed for the current
    /// session, under the selected model's provider.
    pub(super) fn thinking_changed(&mut self, state: &str) {
        if let Some(provider) = self
            .settings
            .model
            .as_ref()
            .map(|model| model.provider.clone())
        {
            self.settings
                .session_thinking
                .insert(provider, state.to_string());
        }
    }
}

impl App {
    /// The profile the current session uses: its own choice, else the
    /// configured default.
    pub(crate) fn profile(&self) -> Profile {
        self.session_value(PROFILE_SETTING, Profile::parse, || {
            self.settings.session_profile
        })
        .unwrap_or_else(|| self.settings.config.profile())
    }

    /// Ask the agent to switch the current session to `profile`. Before the
    /// first turn the session id is reserved here, so the choice lands on the
    /// session that turn uses. Returns whether the agent accepted the request.
    pub(crate) async fn request_profile(
        &mut self,
        op_tx: &mpsc::Sender<AgentOp>,
        profile: Profile,
    ) -> bool {
        let session_id = self.session_for_turn(op_tx).await;
        // The answer comes back as `SessionSettingChanged`; every profile is
        // a value of the setting, so the reply itself is not awaited here.
        let (reply, _answer) = tokio::sync::oneshot::channel();
        op_tx
            .send(AgentOp::SetSessionSetting {
                session_id,
                name: PROFILE_SETTING.to_string(),
                value: profile.as_str().to_string(),
                reply,
            })
            .await
            .is_ok()
    }

    /// Make `profile` the configured default: write it to the global config
    /// and hand the agent the new config, so later sessions start in it.
    pub(crate) async fn save_profile(&mut self, op_tx: &mpsc::Sender<AgentOp>, profile: Profile) {
        self.persist_config("profile", |cfg| cfg.set_profile(profile));
        self.refresh_agent_config(op_tx).await;
    }
}

#[cfg(test)]
mod tests;
