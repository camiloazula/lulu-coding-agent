//! Choosing a model (the design spec's §10 `/model`, Settings › Model): each
//! configured provider's live list of models, and the words that say what a
//! provider is.
//!
//! The lists are fetched live when a picker opens (no cache), and again for a
//! provider whose key or base URL changed. A fetch is a task of its own
//! writing into shared state the picker reads whenever it draws; it is
//! aborted when the picker goes ([`ModelList`]'s `Drop`). A provider that
//! lists no model says why: loading, none, or its error.
//!
//! Making a listed model the one in use is the agent's `AgentOp::SwapModel`
//! (persist it and hot-swap); the sampling settings of the model in use are in
//! [`settings`].

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use config::{BackendProtocol, Config, ProviderName};

use crate::present::{Unset, FACT_SEPARATOR};
use crate::provider_ops::strict_tools;

pub mod settings;

/// How long a picker waits for a provider's model list before reporting a
/// timeout. Interactive budget, deliberately short: the user is looking at
/// the row it would fill.
pub const MODEL_LIST_TIMEOUT: Duration = Duration::from_secs(8);

/// Where one provider's model list stands.
#[derive(Debug)]
pub enum ModelListState {
    Loading,
    /// Bare model names for this provider (no `provider:` prefix).
    Loaded(Vec<String>),
    Error(String),
}

/// One provider's live model-list fetch. The fetch is aborted on drop, so
/// closing the picker cancels requests in flight.
#[derive(Debug)]
pub struct ModelList {
    pub provider: ProviderName,
    pub state: Arc<Mutex<ModelListState>>,
    pub fetch: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for ModelList {
    fn drop(&mut self) {
        if let Some(fetch) = self.fetch.take() {
            fetch.abort();
        }
    }
}

impl ModelList {
    /// Start `provider`'s fetch (it needs a running tokio runtime).
    pub fn start(provider: ProviderName, cfg: &Config) -> Self {
        let state = Arc::new(Mutex::new(ModelListState::Loading));
        let fetch = spawn_models_fetch(Arc::clone(&state), &provider, cfg);
        Self {
            provider,
            state,
            fetch,
        }
    }

    /// Start the fetch over: a new key or base URL can change which models are
    /// listed.
    pub fn restart(&mut self, cfg: &Config) {
        if let Some(old) = self.fetch.take() {
            old.abort();
        }
        *self.state.lock().unwrap_or_else(PoisonError::into_inner) = ModelListState::Loading;
        self.fetch = spawn_models_fetch(Arc::clone(&self.state), &self.provider, cfg);
    }
}

/// Keep `lists` as `cfg` has the providers: one deleted or renamed elsewhere
/// goes, one the config gained starts its fetch, and they stay in name order.
pub fn sync_lists(lists: &mut Vec<ModelList>, cfg: &Config) {
    let names = cfg.provider_names();
    lists.retain(|list| names.contains(&list.provider));
    for name in names {
        if !lists.iter().any(|list| list.provider == name) {
            lists.push(ModelList::start(name, cfg));
        }
    }
    lists.sort_by(|a, b| a.provider.cmp(&b.provider));
}

/// A provider's detail line: what its form edits, as it stands.
pub fn provider_note(provider: &ProviderName, cfg: &Config) -> String {
    let base_url = cfg
        .provider_base_url(provider)
        .unwrap_or_else(|| Unset::Default(None).render());
    let key = crate::present::provider_key_words(cfg, provider);
    let mut facts = vec![format!("base URL {base_url}"), key];
    // The Anthropic protocol has no strict tool calls. A protocol is the
    // provider's setting, never read from its name.
    if cfg.protocol_of(provider) == Some(BackendProtocol::OpenAi) {
        let calls = if strict_tools(provider, cfg) {
            "strict"
        } else {
            "native"
        };
        facts.push(format!("{calls} tool calls"));
    }
    format!("Provider  {}", facts.join(FACT_SEPARATOR))
}

/// What a provider with no key says in its model list when nothing explains it
/// further: the TUI offers `ctrl+e`, the app its Providers section.
pub const NO_API_KEY: &str = "No API key: ctrl+e to add one.";

/// The words of a failed model list for a frontend with its own way to enter
/// a key: a key the list was not asked with says its reason alone, without the
/// TUI's `ctrl+e`; any other failure says what it said.
#[must_use]
pub fn list_error_words(message: &str) -> String {
    if message == NO_API_KEY {
        return "No API key.".to_string();
    }
    crate::present::KeyNotUsed::ALL
        .into_iter()
        .find(|reason| reason.line() == message)
        .map_or_else(|| message.to_string(), |reason| reason.reason().to_string())
}

/// Spawn the live model-list fetch for one provider, writing bare model names
/// into `state`. Returns `None` (and sets the error) when the official cloud
/// has no API key, so the fetch never starts; a custom `base_url` may be
/// keyless and is always asked.
pub fn spawn_models_fetch(
    state: Arc<Mutex<ModelListState>>,
    provider: &ProviderName,
    cfg: &Config,
) -> Option<tokio::task::JoinHandle<()>> {
    spawn_models_fetch_within(state, provider, cfg, MODEL_LIST_TIMEOUT)
}

/// [`spawn_models_fetch`] with an explicit deadline, so a test can exercise the
/// timeout branch without waiting the interactive budget.
pub fn spawn_models_fetch_within(
    state: Arc<Mutex<ModelListState>>,
    provider: &ProviderName,
    cfg: &Config,
    timeout: Duration,
) -> Option<tokio::task::JoinHandle<()>> {
    if providers::resolver::api_key_missing(provider, cfg) {
        let words = if cfg.keyring_unavailable() {
            cfg.keyring_unavailable_note(provider)
        } else if let Some(unused) = crate::present::KeyNotUsed::of(cfg, provider) {
            unused.line().to_string()
        } else {
            NO_API_KEY.to_string()
        };
        *state.lock().unwrap_or_else(PoisonError::into_inner) = ModelListState::Error(words);
        return None;
    }
    let cfg = cfg.clone();
    let provider = provider.clone();
    Some(tokio::spawn(async move {
        // The picker is interactive, so it needs a deadline the transport does
        // not give it; the helper explains a timeout in terms of the endpoint.
        let next = match providers::resolver::list_models(&provider, &cfg, timeout).await {
            Ok(ids) => ModelListState::Loaded(ids),
            Err(message) => ModelListState::Error(message),
        };
        if let Ok(mut guard) = state.lock() {
            *guard = next;
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frontend with its own way to enter a key says the reason alone.
    #[test]
    fn a_failed_list_says_its_reason_without_the_tuis_keys() {
        assert_eq!(list_error_words(NO_API_KEY), "No API key.");
        for reason in crate::present::KeyNotUsed::ALL {
            assert_eq!(list_error_words(reason.line()), reason.reason());
        }
        assert_eq!(
            list_error_words("connection refused"),
            "connection refused",
            "any other failure says what it said"
        );
    }
}
