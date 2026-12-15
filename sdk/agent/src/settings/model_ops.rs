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

use std::sync::{Arc, Mutex};
use std::time::Duration;

use capabilities_core::RecoverPoisonedLock;
use config::{BackendProtocol, Config, ProviderName};

use crate::present::{ActionWords, Unset, FACT_SEPARATOR};
use crate::settings::provider_ops::{strict_tools, ProviderProblem};

pub mod sampling;
// `sampling` at the path the clients name.
pub use sampling as settings;

/// How long a picker waits for a provider's model list before reporting a
/// timeout. Interactive budget, deliberately short: the user is looking at
/// the row it would fill.
pub const MODEL_LIST_TIMEOUT: Duration = Duration::from_secs(8);

/// Where one provider's model list stands.
#[derive(Debug, PartialEq, Eq)]
pub enum ModelListState {
    Loading,
    /// Bare model names for this provider (no `provider:` prefix).
    Loaded(Vec<String>),
    /// The fetch failed, or was never started: what is wrong, in a short line
    /// and the raw words behind it.
    Error(ProviderProblem),
}

impl ModelListState {
    /// What the list says is wrong with its provider: the fetch failed, or
    /// was never started ([`provider_problem`]). `None` while it loads, and
    /// for a provider that answered, with models or none.
    #[must_use]
    pub fn problem(&self) -> Option<&ProviderProblem> {
        match self {
            Self::Error(why) => Some(why),
            Self::Loading | Self::Loaded(_) => None,
        }
    }
}

/// What is wrong with `provider` that the config alone tells, without asking
/// its server, in `words`' words: its protocol cannot be resolved, or it is
/// the official cloud with no key to send (the keyring cannot be read, a key
/// is held and not used, or there is none). `None` when nothing in the config
/// stops it; a server that does not answer is the model list's to say
/// ([`ModelListState::problem`]). A frontend marks a provider with either as
/// one that does not work.
#[must_use]
pub fn provider_problem(
    provider: &ProviderName,
    cfg: &Config,
    words: ActionWords,
) -> Option<ProviderProblem> {
    if let Err(why) = providers::resolver::protocol_for(provider, cfg) {
        return Some(ProviderProblem::plain(format!("It cannot be used: {why}.")));
    }
    if !providers::resolver::api_key_missing(provider, cfg) {
        return None;
    }
    Some(ProviderProblem::plain(if cfg.keyring_unavailable() {
        cfg.keyring_unavailable_note(provider)
    } else if let Some(unused) = crate::present::KeyNotUsed::of(cfg, provider) {
        unused.line(words)
    } else {
        words.no_api_key().to_string()
    }))
}

/// What is wrong with `provider`, from every source a frontend has: its config
/// ([`provider_problem`]) first, then what its model list says
/// ([`ModelListState::problem`]) when it was asked. `None` when nothing says it
/// does not work.
#[must_use]
pub fn problem_of(
    provider: &ProviderName,
    cfg: &Config,
    words: ActionWords,
    list: Option<&ModelListState>,
) -> Option<ProviderProblem> {
    provider_problem(provider, cfg, words)
        .or_else(|| list.and_then(ModelListState::problem).cloned())
}

/// [`problem_of`] for the list of `provider` among `lists`, which it reads.
#[must_use]
pub fn problem_in(
    lists: &[ModelList],
    provider: &ProviderName,
    cfg: &Config,
    words: ActionWords,
) -> Option<ProviderProblem> {
    let list = lists.iter().find(|list| &list.provider == provider);
    let state = list.map(|list| list.state.lock().recover_poisoned());
    problem_of(provider, cfg, words, state.as_deref())
}

/// One provider's live model-list fetch. The fetch is aborted on drop, so
/// closing the picker cancels requests in flight.
#[derive(Debug)]
pub struct ModelList {
    pub provider: ProviderName,
    pub state: Arc<Mutex<ModelListState>>,
    pub fetch: Option<tokio::task::JoinHandle<()>>,
    /// Whose words the failure of the fetch is written in.
    pub words: ActionWords,
}

impl Drop for ModelList {
    fn drop(&mut self) {
        if let Some(fetch) = self.fetch.take() {
            fetch.abort();
        }
    }
}

impl ModelList {
    /// Start `provider`'s fetch (it needs a running tokio runtime); a failure
    /// is worded for `words`.
    pub fn start(provider: ProviderName, cfg: &Config, words: ActionWords) -> Self {
        let state = Arc::new(Mutex::new(ModelListState::Loading));
        let fetch = spawn_models_fetch(Arc::clone(&state), &provider, cfg, words);
        Self {
            provider,
            state,
            fetch,
            words,
        }
    }

    /// Start the fetch over: a new key or base URL can change which models are
    /// listed.
    pub fn restart(&mut self, cfg: &Config) {
        if let Some(old) = self.fetch.take() {
            old.abort();
        }
        *self.state.lock().recover_poisoned() = ModelListState::Loading;
        self.fetch = spawn_models_fetch(Arc::clone(&self.state), &self.provider, cfg, self.words);
    }
}

/// Keep `lists` as `cfg` has the providers: one deleted or renamed elsewhere
/// goes, one the config gained starts its fetch, and they stay in name order.
/// `words` is the frontend's, for the lists it starts; one already there keeps
/// the words it began with.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn sync_lists(lists: &mut Vec<ModelList>, cfg: &Config, words: ActionWords) {
    let names = cfg.provider_names();
    lists.retain(|list| names.contains(&list.provider));
    for name in names {
        if !lists.iter().any(|list| list.provider == name) {
            lists.push(ModelList::start(name, cfg, words));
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

/// Spawn the live model-list fetch for one provider, writing bare model names
/// into `state`. Returns `None` (and sets the error) when the official cloud
/// has no API key, so the fetch never starts; a custom `base_url` may be
/// keyless and is always asked.
pub fn spawn_models_fetch(
    state: Arc<Mutex<ModelListState>>,
    provider: &ProviderName,
    cfg: &Config,
    words: ActionWords,
) -> Option<tokio::task::JoinHandle<()>> {
    spawn_models_fetch_within(state, provider, cfg, words, MODEL_LIST_TIMEOUT)
}

/// [`spawn_models_fetch`] with an explicit deadline, so a test can exercise the
/// timeout branch without waiting the interactive budget.
pub fn spawn_models_fetch_within(
    state: Arc<Mutex<ModelListState>>,
    provider: &ProviderName,
    cfg: &Config,
    words: ActionWords,
    timeout: Duration,
) -> Option<tokio::task::JoinHandle<()>> {
    if providers::resolver::api_key_missing(provider, cfg) {
        let problem = provider_problem(provider, cfg, words)
            .unwrap_or_else(|| ProviderProblem::plain(words.no_api_key()));
        *state.lock().recover_poisoned() = ModelListState::Error(problem);
        return None;
    }
    let cfg = cfg.clone();
    let provider = provider.clone();
    Some(tokio::spawn(async move {
        // The picker is interactive, so it needs a deadline the transport does
        // not give it; a timeout is said in terms of the endpoint.
        let next = match providers::resolver::list_models(&provider, &cfg, timeout).await {
            Ok(ids) => ModelListState::Loaded(ids),
            Err(error) => {
                let host = providers::resolver::host_of(&providers::resolver::resolved_base_url(
                    &provider, &cfg,
                ));
                let secrets = providers::probe::secrets_of(
                    cfg.api_key(&provider).as_ref(),
                    cfg.provider_base_url(&provider).as_deref(),
                );
                ModelListState::Error(ProviderProblem::of(&error, &host, &secrets))
            }
        };
        if let Ok(mut guard) = state.lock() {
            *guard = next;
        }
    }))
}

#[cfg(test)]
mod tests;
