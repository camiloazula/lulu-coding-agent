//! The model in use and the models each provider's endpoint lists
//! ([`ModelChoice`]): what the model picker offers and `/model` switches.

use std::collections::BTreeMap;
use std::sync::Mutex as StdMutex;

use agent::op_loop::RebuildError;
use agent::ModelRef;

use crate::{AcpState, AgentOp, AskError, Config, ProviderName};

/// How long the picker waits for an endpoint's model list: the budget the
/// agent's metadata probe uses, so a dead local server costs seconds, not
/// a hung session start.
const LIVE_MODELS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(4);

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

impl AcpState {
    pub(crate) fn current_model(&self) -> Option<ModelRef> {
        self.model_choice
            .model
            .lock()
            .ok()
            .and_then(|model| model.clone())
    }

    /// Ask every provider that can be asked (it has a key, or a custom
    /// `base_url` that may be keyless) what models its endpoint offers, in
    /// parallel and within the metadata-probe budget, and remember the
    /// answers for the picker. A provider that fails or times out keeps
    /// whatever it listed before; the config's own entries always show.
    pub(crate) async fn refresh_live_models(&self) {
        self.refresh_live_models_within(LIVE_MODELS_TIMEOUT).await;
    }

    /// [`Self::refresh_live_models`] with each endpoint given `timeout` to
    /// answer (a test on a loaded machine gives a long one).
    pub(crate) async fn refresh_live_models_within(&self, timeout: std::time::Duration) {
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

    pub(crate) fn set_live_models(&self, provider: ProviderName, ids: Vec<String>) {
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
    pub(crate) fn configured_models(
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

    pub(crate) async fn switch_model(
        &self,
        requested_model: ModelRef,
    ) -> Result<String, AskError<RebuildError>> {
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
}
