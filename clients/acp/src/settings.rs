use super::{
    oneshot, util, AcpState, AgentOp, Client, Config, ConfigOptionUpdate, ConnectionTo,
    CurrentModeUpdate, Error, Mode, Provider, Result, SessionConfigOption,
    SessionConfigOptionCategory, SessionConfigSelectOption, SessionId, SessionUpdate,
};

/// How long the picker waits for an endpoint's model list: the budget the
/// agent's metadata probe uses, so a dead local server costs seconds, not
/// a hung session start.
const LIVE_MODELS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(4);
use capability_permission::PermissionConfigExt;
use capability_thinking::ThinkingConfigExt;
use model::ModelRef;

impl AcpState {
    pub(super) fn current_model(&self) -> Option<ModelRef> {
        self.model.lock().ok().and_then(|m| m.clone())
    }

    pub(super) fn current_config(&self) -> Config {
        self.config
            .lock()
            .map(|cfg| cfg.clone())
            .unwrap_or_default()
    }

    /// The ACP config options lulu advertises, in the order an editor lays
    /// them out: the permission mode, the model, the reasoning effort for the
    /// active model's provider, and the convention profile. Each carries the
    /// ACP category the editor uses for placement, so Zed shows them where it
    /// shows every agent's mode, model and thought-level pickers. An editor
    /// that takes config options ignores `modes`, which is why the mode is
    /// here as well as there.
    pub(super) fn config_options(&self, conversation: &str) -> Vec<SessionConfigOption> {
        let model = self.current_model();
        let cfg = self.current_config();
        let mut options = Vec::new();

        let mode_choices = Mode::ALL
            .into_iter()
            .map(|mode| {
                let (name, description) = super::server::mode_label(mode);
                SessionConfigSelectOption::new(mode.as_str(), name).description(description)
            })
            .collect::<Vec<_>>();
        options.push(
            SessionConfigOption::select(
                "mode",
                "Permission mode",
                self.session_mode(conversation).as_str(),
                mode_choices,
            )
            .category(SessionConfigOptionCategory::Mode)
            .description("What lulu may do without asking".to_string()),
        );

        // The model, whenever there is one to show: the current selection
        // even when it is the only configured model, since the editor's
        // model picker is where a user looks to see what is answering.
        let models = self.configured_models(&cfg, model.as_ref());
        let active_label = model.as_ref().map(ToString::to_string).unwrap_or_default();
        if !models.is_empty() {
            let mut choices = models
                .iter()
                .map(|m| SessionConfigSelectOption::new(m.clone(), m.clone()))
                .collect::<Vec<_>>();
            if model.is_none() {
                choices.insert(0, SessionConfigSelectOption::new("", "Choose a model…"));
            }
            options.push(
                SessionConfigOption::select("model", "Model", active_label, choices)
                    .category(SessionConfigOptionCategory::Model)
                    .description("The model lulu uses for this session".to_string()),
            );
        }

        if let Some(reference) = &model {
            let provider = reference.provider;
            let current = capability_thinking::current_level(provider);
            let choices = providers::effort_level_names(provider)
                .into_iter()
                .map(|level| SessionConfigSelectOption::new(level, level))
                .collect::<Vec<_>>();
            options.push(
                SessionConfigOption::select("effort", "Reasoning effort", current, choices)
                    .category(SessionConfigOptionCategory::ThoughtLevel)
                    .description("How hard the model reasons before answering".to_string()),
            );
        }

        let current_profile = capability_profile::profile_from_config(&cfg);
        let profile_choices = capability_profile::Profile::ALL
            .iter()
            .map(|profile| {
                SessionConfigSelectOption::new(
                    profile.as_str().to_string(),
                    profile.title().to_string(),
                )
            })
            .collect::<Vec<_>>();
        options.push(
            SessionConfigOption::select(
                "profile",
                "Profile",
                current_profile.as_str().to_string(),
                profile_choices,
            )
            .description("Agent convention profile for instructions and skills".to_string()),
        );

        options
    }

    /// Ask every provider with a key what models its endpoint offers, in
    /// parallel and within the metadata-probe budget, and remember the
    /// answers for the picker. A provider that fails or times out keeps
    /// whatever it listed before; the config's own entries always show.
    pub(super) async fn refresh_live_models(&self) {
        let cfg = self.current_config();
        let providers: Vec<Provider> = Provider::ALL
            .into_iter()
            .filter(|provider| cfg.api_key(*provider).is_some())
            .collect();
        let fetches = providers.iter().map(|provider| {
            let cfg = cfg.clone();
            let provider = *provider;
            async move {
                (
                    provider,
                    providers::resolver::list_models(provider, &cfg, LIVE_MODELS_TIMEOUT).await,
                )
            }
        });
        for (provider, result) in futures::future::join_all(fetches).await {
            match result {
                Ok(ids) => {
                    self.set_live_models(provider, ids);
                }
                Err(error) => {
                    tracing::debug!(%provider, %error, "ACP model picker: live list unavailable");
                }
            }
        }
    }

    pub(super) fn set_live_models(&self, provider: Provider, ids: Vec<String>) {
        if let Ok(mut live) = self.live_models.lock() {
            live.insert(provider, ids);
        }
    }

    /// The models the picker offers, as canonical `provider:id` labels: what
    /// each provider's endpoint listed, plus the config's own entries, plus
    /// the active selection if it is among neither. Deduped and sorted for
    /// a stable order. These are wire STRINGS; `set_config_option` parses
    /// the chosen one back into a [`ModelRef`].
    pub(super) fn configured_models(
        &self,
        cfg: &Config,
        current: Option<&ModelRef>,
    ) -> Vec<String> {
        let mut models: Vec<String> = cfg
            .providers
            .iter()
            .flat_map(|(provider, provider_cfg)| {
                provider_cfg
                    .models
                    .keys()
                    .map(move |id| ModelRef::new(*provider, id.clone()).to_string())
            })
            .collect();
        if let Ok(live) = self.live_models.lock() {
            for (provider, ids) in live.iter() {
                models.extend(
                    ids.iter()
                        .map(|id| ModelRef::new(*provider, id.clone()).to_string()),
                );
            }
        }
        if let Some(current) = current.map(ToString::to_string) {
            if !models.contains(&current) {
                models.push(current);
            }
        }
        models.sort();
        models.dedup();
        models
    }

    /// Apply a `session/set_config_option` for the thread whose conversation
    /// is `conversation`: its permission mode (a per-session live setting),
    /// the model (via `SetModel`), the active provider's reasoning effort (a
    /// live process-global knob) or the profile.
    pub(super) async fn set_config_option(
        &self,
        conversation: &str,
        id: &str,
        value: String,
    ) -> Result<()> {
        match id {
            "mode" => {
                let mode = Mode::parse(&value).ok_or_else(|| {
                    Error::invalid_params().data(format!("unknown permission mode `{value}`"))
                })?;
                self.apply_permission_mode(conversation, mode)
                    .await
                    .map_err(util::internal_error)?;
            }
            "profile" => {
                let profile = capability_profile::Profile::parse(&value).ok_or_else(|| {
                    Error::invalid_params().data(format!("unknown profile `{value}`"))
                })?;
                let text = self
                    .apply_profile(profile)
                    .await
                    .map_err(util::internal_error)?;
                tracing::info!(message = %text, "updated ACP profile setting");
            }
            "model" => {
                // THE wire boundary: a protocol string becomes a typed
                // selection here, once, and nothing downstream re-parses it.
                let reference: ModelRef =
                    value.parse().map_err(|error: model::ModelRefParseError| {
                        Error::invalid_params().data(error.to_string())
                    })?;
                let provider_changed = self
                    .current_model()
                    .is_none_or(|current| current.provider != reference.provider);
                self.switch_model(reference)
                    .await
                    .map_err(util::internal_error)?;
                // The refreshed options list the new provider's catalogue.
                if provider_changed {
                    self.refresh_live_models().await;
                }
            }
            "effort" => {
                let Some(current_model) = self.current_model() else {
                    return Err(Error::invalid_params()
                        .data("assign a model before selecting reasoning effort"));
                };
                let provider = current_model.provider;
                let valid = providers::effort_level_names(provider);
                if !valid.iter().any(|level| level.eq_ignore_ascii_case(&value)) {
                    return Err(Error::invalid_params().data(format!(
                        "unknown reasoning effort `{value}` for {}; use one of: {}",
                        provider.as_str(),
                        valid.join(", ")
                    )));
                }
                self.apply_thinking(provider, &value)
                    .await
                    .map_err(util::internal_error)?;
            }
            _ => {
                return Err(Error::invalid_params().data(format!("unknown config option `{id}`")));
            }
        }
        Ok(())
    }

    pub(super) async fn apply_profile(
        &self,
        profile: capability_profile::Profile,
    ) -> std::result::Result<String, String> {
        let _settings = self.settings.lock().await;
        let mut runtime = self.current_config();
        capability_profile::set_config_profile(&mut runtime, profile);
        self.reload_runtime_config(runtime.clone()).await?;
        if let Ok(mut cfg) = self.config.lock() {
            *cfg = runtime;
        }
        {
            let mut cfg = self
                .global_config
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            capability_profile::set_config_profile(&mut cfg, profile);
            if let Err(error) = config::save_user_config(&cfg) {
                tracing::warn!(error = %error, "failed to save ACP profile setting");
            }
        }
        Ok(capability_profile::format_status(profile))
    }

    pub(super) async fn switch_model(
        &self,
        requested: ModelRef,
    ) -> std::result::Result<String, String> {
        let _settings = self.settings.lock().await;
        let (tx, rx) = oneshot::channel();
        self.op_tx
            .send(AgentOp::SetModel {
                model: requested.clone(),
                // Carry ACP's current runtime state so permission/profile/
                // thinking changes are not reset by the rebuild.
                cfg: Some(self.current_config()),
                session_id: self.active_conversation(),
                reply: tx,
            })
            .await
            .map_err(|_| "agent channel closed".to_string())?;
        // The agent echoes back the selection it adopted; fall back to what we
        // asked for if it reported none.
        let resolved = rx
            .await
            .map_err(|_| "agent dropped the reply".to_string())??
            .unwrap_or_else(|| requested.clone());

        // Store what the agent ADOPTED, not what we asked for. Storing
        // `requested` while returning `resolved` let the two diverge silently:
        // the reply is the agent's authority on which bundle is live, so
        // persisting anything else would leave ACP's state, the config on disk
        // and the running agent disagreeing.
        if let Ok(mut model) = self.model.lock() {
            *model = Some(resolved.clone());
        }
        if let Ok(mut cfg) = self.config.lock() {
            cfg.model = Some(resolved.clone());
        }
        self.persist_global_config(|cfg| cfg.model = Some(resolved.clone()));
        Ok(resolved.to_string())
    }

    /// The permission mode `conversation` runs in: the one it chose this
    /// session, else the configured default.
    pub(super) fn session_mode(&self, conversation: &str) -> Mode {
        self.modes
            .get(conversation)
            .unwrap_or_else(|| self.current_config().default_permission_mode())
    }

    /// Tell the editor thread `sid` its mode changed from a command or a
    /// session boundary, so the mode picker (and the `mode` config option)
    /// follow it.
    pub(super) fn announce_mode(
        &self,
        cx: &ConnectionTo<Client>,
        sid: &SessionId,
        conversation: &str,
    ) -> Result<()> {
        let mode = self.session_mode(conversation);
        self.chunk(
            cx,
            sid,
            SessionUpdate::CurrentModeUpdate(CurrentModeUpdate::new(mode.as_str())),
        )?;
        self.chunk(
            cx,
            sid,
            SessionUpdate::ConfigOptionUpdate(ConfigOptionUpdate::new(
                self.config_options(conversation),
            )),
        )
    }

    /// Run a session boundary for `conversation` alone: `boundary` sends the
    /// agent op and waits for its reply. On success the conversation is back
    /// at the configured default; every other conversation keeps its mode,
    /// as the agent's sessions do. No mode change for `conversation` can
    /// cross it (see [`crate::modes`]).
    pub(super) async fn session_boundary(
        &self,
        conversation: &str,
        boundary: impl std::future::Future<Output = std::result::Result<(), String>>,
    ) -> std::result::Result<(), String> {
        let order = self.modes.order(conversation);
        let _order = order.lock().await;
        boundary.await?;
        self.modes.boundary(conversation);
        Ok(())
    }

    /// Switch `conversation`'s permission mode. The agent applies it at
    /// once, mid-turn included, to that session only. Nothing is written to
    /// the config: a change lasts for the session.
    pub(super) async fn apply_permission_mode(
        &self,
        conversation: &str,
        mode: Mode,
    ) -> std::result::Result<(), String> {
        let order = self.modes.order(conversation);
        let _order = order.lock().await;
        self.modes.issue(conversation);
        let (reply, answer) = oneshot::channel();
        let answer = match self
            .op_tx
            .send(AgentOp::SetSessionSetting {
                session_id: conversation.to_string(),
                name: capability_permission::MODE_SETTING.to_string(),
                value: mode.as_str().to_string(),
                reply,
            })
            .await
        {
            Ok(()) => answer
                .await
                .map_err(|_| "agent dropped the reply".to_string())
                .and_then(|answer| answer),
            Err(_) => Err("agent channel closed".to_string()),
        };
        self.modes.answered(
            conversation,
            answer.as_deref().ok().map(Mode::from_config_str),
        );
        answer.map(drop)
    }

    pub(super) async fn reload_runtime_config(
        &self,
        cfg: Config,
    ) -> std::result::Result<Option<ModelRef>, String> {
        let (reply, response) = oneshot::channel();
        self.op_tx
            .send(AgentOp::ReloadConfig {
                cfg,
                session_id: self.active_conversation(),
                reply,
            })
            .await
            .map_err(|_| "agent channel closed".to_string())?;
        response
            .await
            .map_err(|_| "agent dropped the reply".to_string())?
    }

    pub(super) async fn apply_thinking(
        &self,
        provider: Provider,
        value: &str,
    ) -> std::result::Result<String, String> {
        let _settings = self.settings.lock().await;
        let previous = capability_thinking::current_level(provider);
        let canonical = value.to_ascii_lowercase();
        let mut runtime = self.current_config();
        runtime.set_thinking_effort(provider.as_str(), &canonical);
        if let Err(error) = self.reload_runtime_config(runtime.clone()).await {
            capability_thinking::set_level(provider, &previous);
            return Err(error);
        }
        if let Ok(mut cfg) = self.config.lock() {
            *cfg = runtime;
        }
        capability_thinking::set_level(provider, &canonical);
        self.persist_global_config(|cfg| {
            cfg.set_thinking_effort(provider.as_str(), &canonical);
        });
        Ok(canonical)
    }

    fn persist_global_config(&self, f: impl FnOnce(&mut Config)) {
        let mut saved = None;
        if let Ok(mut cfg) = self.global_config.lock() {
            f(&mut cfg);
            saved = Some(cfg.clone());
        }
        if let Some(cfg) = saved {
            if let Err(error) = config::save_user_config(&cfg) {
                tracing::warn!(error = %error, "failed to save ACP command setting");
            }
        }
    }
}
