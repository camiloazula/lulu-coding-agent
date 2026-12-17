use super::{
    util, AcpState, AgentOp, AskError, Client, Config, ConfigOptionUpdate, ConnectionTo,
    CurrentModeUpdate, Error, Mode, ProviderName, Result, SessionConfigOption,
    SessionConfigOptionCategory, SessionConfigSelectOption, SessionId, SessionNotification,
    SessionUpdate, SettingsError,
};

/// How long the picker waits for an endpoint's model list: the budget the
/// agent's metadata probe uses, so a dead local server costs seconds, not
/// a hung session start.
const LIVE_MODELS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(4);

/// How long a session start or a check waits for the keyring to say which keys
/// servers are owed are kept: a keyring that asks the person first never
/// holds up the editor; its answer lands in the book later.
const KEY_READ_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex as StdMutex};

use tokio::sync::Mutex;

use agent::capabilities_core::SecretEnv;
use agent::config::Profile;
use agent::op_loop::RebuildError;
use agent::present;
use agent::{ModelRef, SessionSettingError};
use capability_permission::PermissionConfigExt;

/// The config in force, the user-global config ACP edits and the file it
/// is saved to, and the lock a settings change holds. Each keeps its own
/// lock.
pub(crate) struct ConfigFiles {
    /// Serialize settings transactions that rebuild the bundle or update a
    /// process-global capability knob. This is separate from `prompt`: mode,
    /// effort and profile changes (per-session live settings, no rebuild) are
    /// allowed during a turn, while model changes wait for the prompt
    /// boundary. An effort change takes this lock alone: its levels and its
    /// per-provider slot follow the model, so it waits out a switch.
    pub(crate) settings: Mutex<()>,
    /// The runtime config, used to enumerate the configured models for the
    /// model dropdown.
    pub(crate) config: StdMutex<Config>,
    /// The writable user-global config. ACP settings persist here without
    /// leaking project-local overlays into the Lulu home's `config.yaml`.
    pub(crate) global_config: StdMutex<Config>,
    /// Where [`Self::global_config`] is saved: the client's choice, the
    /// user's `config.yaml` in the Lulu home for `lulu acp`.
    pub(crate) config_file: std::path::PathBuf,
}

/// The user-global config ACP edits, and the file it is saved to: the
/// client's choice (`lulu acp` passes the Lulu home's `config.yaml`).
pub(crate) struct GlobalConfig {
    pub(crate) config: Arc<Config>,
    pub(crate) file: std::path::PathBuf,
}

impl GlobalConfig {
    pub(crate) const fn new(cfg: Arc<Config>, file: std::path::PathBuf) -> Self {
        Self { config: cfg, file }
    }
}

/// The model in use, and the models each provider's endpoint lists. Each
/// keeps its own lock.
pub(crate) struct ModelChoice {
    /// The active selection — mutated when the client picks a different model
    /// via `session/set_config_option`. Drives the model + reasoning-effort
    /// config-option dropdowns. Typed: the ACP wire carries a string, but it is
    /// parsed once on the way in and rendered on the way out.
    pub(crate) model: StdMutex<Option<ModelRef>>,
    /// The models each provider's endpoint listed when last asked, as bare
    /// ids: what the model picker shows beyond the config's own entries, so
    /// a local server's whole catalogue is selectable. Fetched at session
    /// start and again when the selection moves to another provider.
    pub(crate) live_models: StdMutex<BTreeMap<ProviderName, Vec<String>>>,
}

/// What each thread's editor was last sent of the config options.
pub(crate) struct SentOptions {
    /// The ids of the config options last sent to the editor for each
    /// conversation, in order: the router compares them to the options now (a
    /// detected engine adds the `thinking` one) and announces the list when
    /// they differ.
    pub(crate) sent_option_ids: StdMutex<BTreeMap<String, Vec<String>>>,
}

/// The keys the MCP servers are owed: the book they are read from and
/// saved to, and the plugins' servers that ask for one. Each keeps its own
/// lock.
pub(crate) struct ServerKeyBooks {
    /// The keys MCP servers are owed from the credential store, and the store
    /// (`agent::server_keys`): set by the client's boot. With none, the config
    /// options list no key.
    pub(crate) server_keys: StdMutex<Option<agent::server_keys::KeyBook>>,
    /// The servers plugins bundle that are owed keys, as the last look at the
    /// plugin folders found them (`settings::read_server_keys`): the config
    /// options are built on every step, so they never read the folders.
    pub(crate) plugin_key_servers: StdMutex<Vec<agent::capabilities_core::ServerSecrets>>,
}

impl AcpState {
    /// Keep the keys MCP servers are owed in `book`: the config options then
    /// list one for each key a server declares.
    pub(crate) fn set_server_keys(&self, book: agent::server_keys::KeyBook) {
        if let Ok(mut held) = self.key_books.server_keys.lock() {
            *held = Some(book);
        }
    }

    /// The book of server keys, when the boot gave ACP a credential store.
    fn server_key_book(&self) -> Option<agent::server_keys::KeyBook> {
        self.key_books
            .server_keys
            .lock()
            .ok()
            .and_then(|held| held.clone())
    }

    /// Look at the plugins again for the keys their servers declare, then read
    /// every declared key from the store, so the options sent next say `set`
    /// or `missing` rather than `checking`. The plugin folders are read off
    /// the executor, and the keyring is given [`KEY_READ_WAIT`]: a keyring
    /// that waits on the person never holds up a session's start; a key it
    /// answers for later says `checking` until then.
    pub(super) async fn read_server_keys(&self) {
        let Some(book) = self.server_key_book() else {
            return;
        };
        let cfg = self.current_config();
        let dirs = self
            .threads
            .workspace_dirs
            .lock()
            .map(|held| held.clone())
            .unwrap_or_default();
        let scanned = tokio::task::spawn_blocking(move || {
            let mut servers: Vec<agent::capabilities_core::ServerSecrets> = Vec::new();
            for secrets in capability_plugins::sheet::entries(&cfg, &dirs)
                .into_iter()
                .flat_map(|entry| entry.secrets)
            {
                if !servers.iter().any(|held| held.server == secrets.server) {
                    servers.push(secrets);
                }
            }
            servers
        })
        .await;
        if let (Ok(servers), Ok(mut held)) = (scanned, self.key_books.plugin_key_servers.lock()) {
            *held = servers;
        }
        let accounts: Vec<String> = self
            .server_key_rows()
            .iter()
            .filter(|row| !row.read_only())
            .map(|row| row.account.clone())
            .collect();
        let _ = tokio::time::timeout(KEY_READ_WAIT, book.refresh(accounts)).await;
    }

    /// The keys every server declares, the user's own and the plugins' (as
    /// [`Self::read_server_keys`] last found them): the rows the config
    /// options show. Empty without a credential store. Reads no folder and no
    /// keyring: the options are built on every step's usage report.
    fn server_key_rows(&self) -> Vec<agent::server_keys::KeyRow> {
        let Some(book) = self.server_key_book() else {
            return Vec::new();
        };
        let cfg = self.current_config();
        let mut declared = agent::mcp_config::server_secrets(&cfg);
        if let Ok(plugins) = self.key_books.plugin_key_servers.lock() {
            for secrets in plugins.iter() {
                if !declared.iter().any(|held| held.server == secrets.server) {
                    declared.push(secrets.clone());
                }
            }
        }
        agent::server_keys::key_rows(&declared, &book, &SecretEnv::of_config(&cfg))
    }

    /// Put first among each of `entries`' notes, as `/plugins` lists them,
    /// one per key its servers are owed, in the words `/status` prints (`key
    /// missing: Tavily API key`): read from the keyring first, within
    /// [`KEY_READ_WAIT`].
    pub(super) async fn add_plugin_key_notes(
        &self,
        entries: &mut [capability_plugins::sheet::Entry],
    ) {
        let Some(book) = self.server_key_book() else {
            return;
        };
        let declared: Vec<_> = entries
            .iter()
            .flat_map(|entry| entry.secrets.iter().cloned())
            .collect();
        let env = SecretEnv::of_config(&self.current_config());
        // A key read from the environment is never asked of the keyring.
        let accounts = agent::server_keys::key_rows(&declared, &book, &env)
            .into_iter()
            .filter(|row| !row.read_only())
            .map(|row| row.account);
        let _ = tokio::time::timeout(KEY_READ_WAIT, book.refresh(accounts)).await;
        for entry in entries {
            let notes = agent::server_keys::key_rows(&entry.secrets, &book, &env)
                .iter()
                .map(agent::server_keys::KeyRow::value_text)
                .collect::<Vec<_>>();
            entry.notes.splice(0..0, notes);
        }
    }

    pub(crate) fn set_startup_notices(&self, notices: Vec<String>) {
        if let Ok(mut held) = self.startup_notices.lock() {
            *held = notices;
        }
    }

    /// The notices not yet shown, once: a second call finds none.
    pub(crate) fn take_startup_notices(&self) -> Vec<String> {
        self.startup_notices
            .lock()
            .map(|mut held| std::mem::take(&mut *held))
            .unwrap_or_default()
    }

    pub(super) fn current_model(&self) -> Option<ModelRef> {
        self.model_choice
            .model
            .lock()
            .ok()
            .and_then(|model| model.clone())
    }

    pub(super) fn current_config(&self) -> Config {
        self.config_files
            .config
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
            // The value is the model's `provider:id` string (what
            // `set_config_option` parses back, a provider name with a space
            // included); the label an editor shows is `provider · id`.
            let mut choices = models
                .iter()
                .map(|reference| {
                    SessionConfigSelectOption::new(
                        reference.to_string(),
                        format!("{} · {}", reference.provider, reference.id),
                    )
                })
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
            let provider = &reference.provider;
            let current = self.shown_effort(conversation, reference);
            // The levels are the ones lulu can back for the model
            // (`agent::effort_levels_for`): its list's where it published some,
            // else those the person declared; none for a model or engine that
            // takes no effort, one lulu cannot tell, or a provider whose
            // protocol is unresolved, so there is nothing to pick.
            let choices = agent::effort_levels_for(&cfg, reference)
                .into_iter()
                .map(|level| SessionConfigSelectOption::new(level, agent::text::label(level)))
                .collect::<Vec<_>>();
            // Thinking comes first, where the engine has an independent
            // switch. Effort stays listed while thinking is off: the options
            // are static, and the stored level applies again when it is on.
            let thinking = self.session_thinking(conversation, provider);
            let has_thinking = thinking.is_some();
            if let Some(state) = thinking {
                options.push(
                    SessionConfigOption::select(
                        "thinking",
                        "Thinking",
                        state,
                        vec![
                            SessionConfigSelectOption::new("on", "On"),
                            SessionConfigSelectOption::new("off", "Off"),
                        ],
                    )
                    .description(
                        "Whether the model thinks at all; the effort is kept while it is off"
                            .to_string(),
                    ),
                );
            }
            if !choices.is_empty() {
                options.push(
                    SessionConfigOption::select("effort", "Reasoning effort", current, choices)
                        .category(SessionConfigOptionCategory::ThoughtLevel)
                        .description(if has_thinking {
                            "How hard the model reasons before answering; used while thinking is on"
                                .to_string()
                        } else {
                            "How hard the model reasons before answering".to_string()
                        }),
                );
            }
        }

        let current_profile = self.session_profile(conversation);
        let profile_choices = Profile::ALL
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

        let cfg = self.current_config();
        options.extend(self.server_key_rows().iter().map(|row| {
            let name =
                agent::mcp_config::server_name(&row.server, row.plugin.as_deref(), None, &cfg);
            key_option(row, &name)
        }));
        options
    }

    /// Ask every provider that can be asked (it has a key, or a custom
    /// `base_url` that may be keyless) what models its endpoint offers, in
    /// parallel and within the metadata-probe budget, and remember the
    /// answers for the picker. A provider that fails or times out keeps
    /// whatever it listed before; the config's own entries always show.
    pub(super) async fn refresh_live_models(&self) {
        self.refresh_live_models_within(LIVE_MODELS_TIMEOUT).await;
    }

    /// [`Self::refresh_live_models`] with each endpoint given `timeout` to
    /// answer (a test on a loaded machine gives a long one).
    pub(super) async fn refresh_live_models_within(&self, timeout: std::time::Duration) {
        let cfg = self.current_config();
        let providers: Vec<ProviderName> = cfg
            .provider_names()
            .into_iter()
            .filter(|provider| !agent::providers::resolver::api_key_missing(provider, &cfg))
            .collect();
        let fetches = providers.into_iter().map(|provider| {
            let cfg = cfg.clone();
            async move {
                let result =
                    agent::providers::resolver::list_models(&provider, &cfg, timeout).await;
                (provider, result)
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

    pub(super) fn set_live_models(&self, provider: ProviderName, ids: Vec<String>) {
        if let Ok(mut live) = self.model_choice.live_models.lock() {
            live.insert(provider, ids);
        }
    }

    /// The models the picker offers: what each provider's endpoint listed,
    /// plus the config's own entries, plus the active selection if it is among
    /// neither, whatever the provider is called. Deduped and sorted by
    /// provider name then model id, for a stable order. On the wire a model is
    /// its `provider:id` STRING; `set_config_option` parses the chosen one back
    /// into a [`ModelRef`].
    pub(super) fn configured_models(
        &self,
        cfg: &Config,
        current_model: Option<&ModelRef>,
    ) -> Vec<ModelRef> {
        let mut models: Vec<ModelRef> = cfg
            .providers
            .iter()
            .flat_map(|(provider, provider_cfg)| {
                provider_cfg
                    .models
                    .keys()
                    .map(move |id| ModelRef::new(provider.clone(), id.clone()))
            })
            .collect();
        if let Ok(live) = self.model_choice.live_models.lock() {
            for (provider, ids) in live.iter() {
                models.extend(
                    ids.iter()
                        .map(|id| ModelRef::new(provider.clone(), id.clone())),
                );
            }
        }
        if let Some(current_model) = current_model {
            models.push(current_model.clone());
        }
        models.sort_by(|first, second| {
            (first.provider.as_str(), first.id.as_str())
                .cmp(&(second.provider.as_str(), second.id.as_str()))
        });
        models.dedup();
        models
    }

    /// Apply a `session/set_config_option` for the thread whose conversation
    /// is `conversation`: its permission mode, reasoning effort or profile
    /// (live settings of that session; the effort is the active provider's),
    /// or the model (via `SetModel`).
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
                let profile = Profile::parse(&value).ok_or_else(|| {
                    Error::invalid_params().data(format!("unknown profile `{value}`"))
                })?;
                self.apply_profile(conversation, profile)
                    .await
                    .map_err(util::internal_error)?;
            }
            "model" => {
                // THE wire boundary: a protocol string becomes a typed
                // selection here, once, and nothing downstream re-parses it.
                let reference: ModelRef =
                    value
                        .parse()
                        .map_err(|error: agent::model::ModelRefParseError| {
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
            "thinking" => match self.apply_thinking(conversation, &value).await {
                Ok(_) => {}
                Err(ThinkingRefusal::NoModel) => {
                    return Err(Error::invalid_params()
                        .data("assign a model before turning thinking on or off"));
                }
                Err(ThinkingRefusal::Unsupported) => {
                    return Err(Error::invalid_params().data(present::THINKING_UNSUPPORTED));
                }
                Err(ThinkingRefusal::Unknown) => {
                    return Err(Error::invalid_params().data(format!(
                        "unknown thinking state `{value}`; use one of: on, off"
                    )));
                }
                Err(ThinkingRefusal::Agent(error)) => return Err(util::internal_error(error)),
            },
            "effort" => match self.apply_effort(conversation, &value).await {
                Ok(_) => {}
                Err(EffortRefusal::NoModel) => {
                    return Err(Error::invalid_params()
                        .data("assign a model before selecting reasoning effort"));
                }
                Err(EffortRefusal::Unavailable(reason)) => {
                    return Err(Error::invalid_params().data(reason.notice()));
                }
                Err(EffortRefusal::Unknown { provider, levels }) => {
                    return Err(Error::invalid_params().data(format!(
                        "unknown reasoning effort `{value}` for {}; use one of: {}",
                        provider.as_str(),
                        levels.join(", ")
                    )));
                }
                Err(EffortRefusal::Agent(error)) => return Err(util::internal_error(error)),
            },
            key if key.starts_with(agent::server_keys::KEY_ROW) => {
                self.set_server_key(conversation, key, &value).await?;
            }
            _ => {
                return Err(Error::invalid_params().data(format!("unknown config option `{id}`")));
            }
        }
        Ok(())
    }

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
    ) -> std::result::Result<(), AskError<SessionSettingError>> {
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
    ) -> std::result::Result<(), AskError<SessionSettingError>> {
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

    pub(super) async fn switch_model(
        &self,
        requested_model: ModelRef,
    ) -> std::result::Result<String, AskError<RebuildError>> {
        let _settings = self.config_files.settings.lock().await;
        // The agent echoes back the selection it adopted; fall back to what we
        // asked for if it reported none.
        let resolved = self
            .ask_for(|reply| AgentOp::SetModel {
                model: requested_model.clone(),
                // Carry ACP's current runtime state so permission/profile/
                // thinking changes are not reset by the rebuild.
                cfg: Some(self.current_config()),
                session_id: self.active_conversation(),
                reply,
            })
            .await?
            .unwrap_or_else(|| requested_model.clone());

        // Store what the agent ADOPTED, not what we asked for. Storing
        // `requested_model` while returning `resolved` let the two diverge silently:
        // the reply is the agent's authority on which bundle is live, so
        // persisting anything else would leave ACP's state, the config on disk
        // and the running agent disagreeing.
        if let Ok(mut model) = self.model_choice.model.lock() {
            *model = Some(resolved.clone());
        }
        if let Ok(mut cfg) = self.config_files.config.lock() {
            cfg.model = Some(resolved.clone());
        }
        self.persist_global_config(|cfg| cfg.model = Some(resolved.clone()))
            .await;
        Ok(resolved.to_string())
    }

    /// The permission mode `conversation` runs in: the one it chose this
    /// session, else the configured default.
    pub(super) fn session_mode(&self, conversation: &str) -> Mode {
        self.session_settings
            .get(conversation)
            .unwrap_or_else(|| self.current_config().default_permission_mode())
    }

    /// Tell the editor thread `session_id` its mode changed from a command or a
    /// session boundary, so the mode picker (and the `mode` config option)
    /// follow it.
    pub(super) fn announce_mode(
        &self,
        cx: &ConnectionTo<Client>,
        session_id: &SessionId,
        conversation: &str,
    ) -> Result<()> {
        let mode = self.session_mode(conversation);
        self.chunk(
            cx,
            session_id,
            SessionUpdate::CurrentModeUpdate(CurrentModeUpdate::new(mode.as_str())),
        )?;
        self.announce_config_options(cx, session_id, conversation)
    }

    /// The options as they go to the editor: [`Self::config_options`], their
    /// ids kept per conversation so a later change in the list is told from
    /// no change. Computed under the lock that orders the records, so a list
    /// computed before a model switch never overwrites the switch's.
    pub(super) fn options_for_client(&self, conversation: &str) -> Vec<SessionConfigOption> {
        let Ok(mut sent) = self.sent_options.sent_option_ids.lock() else {
            return self.config_options(conversation);
        };
        let options = self.config_options(conversation);
        sent.insert(conversation.to_string(), option_ids(&options));
        options
    }

    /// Announce the active thread's options when the list of them changed
    /// since the editor last got it, with no command to say so: an engine
    /// detected in the background adds the `thinking` option the moment the
    /// agent reports it. Nothing without an active thread or a change.
    pub(super) fn announce_changed_options(&self) {
        let Some(active) = self
            .threads
            .active_session
            .lock()
            .ok()
            .and_then(|active| active.clone())
        else {
            return;
        };
        let Ok(mut sent) = self.sent_options.sent_option_ids.lock() else {
            return;
        };
        let options = self.config_options(&active.conversation);
        let ids = option_ids(&options);
        if sent.get(&active.conversation) == Some(&ids) {
            return;
        }
        sent.insert(active.conversation.clone(), ids);
        let update = SessionUpdate::ConfigOptionUpdate(ConfigOptionUpdate::new(options));
        // Sent while the record is held, so a list computed first is never
        // sent after one computed later.
        if let Err(error) = active
            .client
            .send_notification(SessionNotification::new(active.id, update))
        {
            tracing::warn!(error = %error, "failed to announce the refreshed ACP config options");
        }
    }

    /// Tell the editor thread `session_id` its config options changed from a
    /// command, so its pickers (the effort selector among them) follow.
    pub(super) fn announce_config_options(
        &self,
        cx: &ConnectionTo<Client>,
        session_id: &SessionId,
        conversation: &str,
    ) -> Result<()> {
        self.chunk(
            cx,
            session_id,
            SessionUpdate::ConfigOptionUpdate(ConfigOptionUpdate::new(
                self.options_for_client(conversation),
            )),
        )
    }

    /// Run a session boundary for `conversation` alone: `boundary` sends the
    /// agent op and waits for its reply. On success the conversation is back
    /// at the configured default; every other conversation keeps its mode,
    /// as the agent's sessions do. No mode change for `conversation` can
    /// cross it (see [`crate::session_settings`]).
    pub(super) async fn session_boundary<T, E>(
        &self,
        conversation: &str,
        boundary: impl std::future::Future<Output = std::result::Result<T, E>>,
    ) -> std::result::Result<T, E> {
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
    ) -> std::result::Result<(), AskError<SessionSettingError>> {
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
    ) -> std::result::Result<(), AskError<SessionSettingError>> {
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
    ) -> std::result::Result<(ProviderName, String), EffortRefusal> {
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
    ) -> std::result::Result<(ProviderName, String), ThinkingRefusal> {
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

    /// Save the user-global config after `edit`. The save may wait up to a second
    /// for another process's save of the file, so it runs on a blocking thread,
    /// never on a runtime worker. A failure is logged: a setting that is only a
    /// default for the next thread is not worth a message
    /// ([`Self::try_persist_global_config`] says it, for the one that is).
    async fn persist_global_config(&self, edit: impl FnOnce(&mut Config)) {
        let _ = self.try_persist_global_config(edit).await;
    }

    /// [`Self::persist_global_config`] saying how it went: the words of the
    /// failure, for a command whose answer must not claim a save that did not
    /// happen.
    async fn try_persist_global_config(
        &self,
        edit: impl FnOnce(&mut Config),
    ) -> Result<(), SettingsError> {
        let mut saved = None;
        if let Ok(mut cfg) = self.config_files.global_config.lock() {
            edit(&mut cfg);
            saved = Some(cfg.clone());
        }
        let Some(cfg) = saved else {
            return Err(SettingsError::Unavailable);
        };
        let path = self.config_files.config_file.clone();
        let saving = tokio::task::spawn_blocking(move || {
            agent::config::save_config_to_path_settling(&path, &cfg, agent::config::Removal::NONE)
        });
        match saving.await {
            // The document takes what the write put on disk.
            Ok(Ok(settled)) => {
                if let Ok(mut cfg) = self.config_files.global_config.lock() {
                    cfg.settle(&settled);
                }
                Ok(())
            }
            Ok(Err(error)) => {
                tracing::warn!(error = %error, "failed to save ACP command setting");
                Err(SettingsError::Save(error))
            }
            Err(error) => {
                tracing::warn!(error = %error, "the ACP command setting save did not finish");
                Err(SettingsError::Unfinished)
            }
        }
    }

    /// Save where provider keys are kept, in the user's own config, and say
    /// how it went. A save that fails changes nothing here either: both
    /// documents go back to what they held, so the answer never claims a choice
    /// the file does not have, and a later save does not write it unasked.
    /// Nothing is rebuilt: the choice applies at the next start. The servers'
    /// key book is told, so no server key is written to the keyring this run
    /// still has.
    pub(super) async fn save_key_store(
        &self,
        conversation: &str,
        store: agent::config::KeyStore,
    ) -> Result<(), SettingsError> {
        let _settings = self.config_files.settings.lock().await;
        let before = (
            self.config_files.config.lock().ok().map(|cfg| cfg.clone()),
            self.config_files
                .global_config
                .lock()
                .ok()
                .map(|cfg| cfg.clone()),
        );
        if let Ok(mut cfg) = self.config_files.config.lock() {
            agent::commands::security::apply_key_store(&mut cfg, store);
        }
        let saved = self
            .try_persist_global_config(|cfg| {
                agent::commands::security::apply_key_store(cfg, store);
            })
            .await;
        if saved.is_err() {
            if let (Some(config), Ok(mut held)) = (before.0, self.config_files.config.lock()) {
                *held = config;
            }
            if let (Some(global), Ok(mut held)) = (before.1, self.config_files.global_config.lock())
            {
                *held = global;
            }
            return saved;
        }
        if let Some(book) = self.server_key_book() {
            book.keyring_chosen_off(store == agent::config::KeyStore::Env);
        }
        // The agent's own copy of the config, for the words a key typed in this
        // run is refused in ([`agent::provider_ops::keyring_refusal`]).
        let _ = self
            .op_tx
            .send(AgentOp::RefreshConfig {
                cfg: self.current_config(),
                session_id: conversation.to_string(),
            })
            .await;
        Ok(())
    }

    /// Make a setting the configured default, as the TUI does: every switch
    /// of a mode, profile, effort or thinking is saved, so a new thread
    /// starts with it. `edit` writes it into the runtime config and the user-global one, which
    /// is saved, and the agent takes the new config at its next idle
    /// boundary, so later sessions start with it. `conversation` is the
    /// thread whose gauge the agent republishes. Waits out a model switch in
    /// flight, as the TUI's save waits out a rebuild, so the config it hands
    /// the agent carries the model the agent is switching to.
    pub(super) async fn save_default(&self, conversation: &str, edit: impl Fn(&mut Config)) {
        let _settings = self.config_files.settings.lock().await;
        self.save_default_holding(conversation, edit).await;
    }

    /// [`Self::save_default`] for a caller that already holds `settings`.
    async fn save_default_holding(&self, conversation: &str, edit: impl Fn(&mut Config)) {
        if let Ok(mut cfg) = self.config_files.config.lock() {
            edit(&mut cfg);
        }
        self.persist_global_config(&edit).await;
        let _ = self
            .op_tx
            .send(AgentOp::RefreshConfig {
                cfg: self.current_config(),
                session_id: conversation.to_string(),
            })
            .await;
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

/// The ids of `options`, in order.
fn option_ids(options: &[SessionConfigOption]) -> Vec<String> {
    options
        .iter()
        .map(|option| option.id.0.to_string())
        .collect()
}

/// A key an MCP server is owed, as an ACP config option: its current value is
/// the state in a word (`set`, `missing`), named in the words `/status`
/// prints, with `check` to read the keyring again and, for a kept key,
/// `forget` to clear it. The option never takes the key: a value sent through
/// an editor sits in its protocol log and its own state (an editor may keep a
/// select's last value and send it again), and in lulu's log at trace level,
/// before lulu could refuse it; and an editor's picker offers no box to type
/// one. The description says how to set it in a terminal instead.
///
/// The option is named for the key and the server it is owed by (`name`, the
/// name the transcript and `/status` say); its id and its account keep the
/// server's id.
fn key_option(row: &agent::server_keys::KeyRow, name: &str) -> SessionConfigOption {
    use agent::server_keys::{set_in_terminal_words, CHECK_WORD, FORGET_WORD, STOP_WORD, USE_WORD};
    let terminal = set_in_terminal_words(row);
    let description = match row.hint() {
        Some(hint) => format!("{hint}. {terminal}"),
        None => terminal,
    };
    // A key read from the environment has one choice, where it comes from
    // and whether it is set: there is no keyring to read again and nothing to
    // forget, and the environment does not change during a run. A plugin's key
    // that waits for the person's consent has the choice that gives it
    // (`Use $VAR`), and one they gave has the choice that takes it back.
    let mut choices = if row.read_only() {
        let mut choices = vec![SessionConfigSelectOption::new(
            row.state.word(),
            row.state_words(),
        )];
        if let Some(label) = row.use_label() {
            choices.push(SessionConfigSelectOption::new(USE_WORD, label));
        }
        if let Some(label) = row.stop_label() {
            choices.push(SessionConfigSelectOption::new(STOP_WORD, label));
        }
        choices
    } else {
        vec![
            SessionConfigSelectOption::new(row.state.word(), row.value_text()),
            SessionConfigSelectOption::new(CHECK_WORD, "Check the keyring again"),
        ]
    };
    if row.is_set() && !row.read_only() {
        choices.push(SessionConfigSelectOption::new(
            FORGET_WORD,
            "Forget the key",
        ));
    }
    SessionConfigOption::select(
        row.id(),
        format!("{} ({name})", row.label()),
        row.state.word(),
        choices,
    )
    .description(description)
}

impl AcpState {
    /// `session/set_config_option` on a key option: `forget` clears the entry
    /// through the one shared op, `check` (or a state word, an editor sending
    /// the value back) reads the keyring again, and anything else is refused
    /// with nothing written: the option takes no key ([`key_option`]).
    async fn set_server_key(&self, conversation: &str, option: &str, value: &str) -> Result<()> {
        use agent::server_keys::{
            no_key_here_words, KeyState, CHECK_WORD, FORGET_WORD, STOP_WORD, USE_WORD,
        };
        let Some(book) = self.server_key_book() else {
            return Err(Error::invalid_params().data(format!("unknown config option `{option}`")));
        };
        let rows = self.server_key_rows();
        let Some(row) = agent::server_keys::find_row(&rows, option) else {
            return Err(Error::invalid_params().data(format!("unknown config option `{option}`")));
        };
        // The person's choice of `Use $VAR` (or to take it back) is the one
        // act that lets lulu read a plugin's key from its environment: it
        // writes the user's own config and the servers start again with it.
        if value == USE_WORD || value == STOP_WORD {
            let allow = value == USE_WORD;
            if allow && row.awaiting().is_none() || !allow && !row.can_stop_using() {
                return Err(Error::invalid_params()
                    .data(format!("`{value}` does not apply to this key now")));
            }
            let row = row.clone();
            self.save_default(conversation, move |cfg| {
                if allow {
                    row.allow(cfg);
                } else {
                    row.stop_using(cfg);
                }
            })
            .await;
            return Ok(());
        }
        if value == CHECK_WORD || KeyState::from_word(value).is_some() {
            if row.read_only() {
                // Nothing to read again: the environment is the one it was.
                return Ok(());
            }
            let _ = tokio::time::timeout(KEY_READ_WAIT, book.refresh([row.account.clone()])).await;
            return Ok(());
        }
        if value != FORGET_WORD {
            return Err(Error::invalid_params().data(no_key_here_words(row)));
        }
        let said = book.edit(row, "").await;
        if said.failed {
            return Err(Error::invalid_params().data(said.text));
        }
        Ok(())
    }
}
