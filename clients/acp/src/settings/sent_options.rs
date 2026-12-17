//! The config options an editor is sent ([`SentOptions`]): what they are
//! for a conversation, a change made through one, and the announcements
//! that tell the editor when they changed.

use std::collections::BTreeMap;
use std::sync::Mutex as StdMutex;

use agent::config::Profile;
use agent::present;
use agent::ModelRef;

use super::server_key_books::key_option;
use crate::session_settings::{EffortRefusal, ThinkingRefusal};
use crate::{
    util, AcpState, Client, ConfigOptionUpdate, ConnectionTo, CurrentModeUpdate, Error, Mode,
    Result, SessionConfigOption, SessionConfigOptionCategory, SessionConfigSelectOption, SessionId,
    SessionNotification, SessionUpdate,
};

/// What each thread's editor was last sent of the config options.
pub(crate) struct SentOptions {
    /// The ids of the config options last sent to the editor for each
    /// conversation, in order: the router compares them to the options now (a
    /// detected engine adds the `thinking` one) and announces the list when
    /// they differ.
    pub(crate) sent_option_ids: StdMutex<BTreeMap<String, Vec<String>>>,
}

impl AcpState {
    /// The ACP config options lulu advertises, in the order an editor lays
    /// them out: the permission mode, the model, the reasoning effort for the
    /// active model's provider, and the convention profile. Each carries the
    /// ACP category the editor uses for placement, so Zed shows them where it
    /// shows every agent's mode, model and thought-level pickers. An editor
    /// that takes config options ignores `modes`, which is why the mode is
    /// here as well as there.
    pub(crate) fn config_options(&self, conversation: &str) -> Vec<SessionConfigOption> {
        let model = self.current_model();
        let cfg = self.current_config();
        let mut options = Vec::new();

        let mode_choices = Mode::ALL
            .into_iter()
            .map(|mode| {
                let (name, description) = crate::server::mode_label(mode);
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

    /// Apply a `session/set_config_option` for the thread whose conversation
    /// is `conversation`: its permission mode, reasoning effort or profile
    /// (live settings of that session; the effort is the active provider's),
    /// or the model (via `SetModel`).
    pub(crate) async fn set_config_option(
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

    /// Tell the editor thread `session_id` its mode changed from a command or a
    /// session boundary, so the mode picker (and the `mode` config option)
    /// follow it.
    pub(crate) fn announce_mode(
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
    pub(crate) fn options_for_client(&self, conversation: &str) -> Vec<SessionConfigOption> {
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
    pub(crate) fn announce_changed_options(&self) {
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
    pub(crate) fn announce_config_options(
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
}

/// The ids of `options`, in order.
fn option_ids(options: &[SessionConfigOption]) -> Vec<String> {
    options
        .iter()
        .map(|option| option.id.0.to_string())
        .collect()
}
