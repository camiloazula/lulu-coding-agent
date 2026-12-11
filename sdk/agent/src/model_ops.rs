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

use crate::present::{Frontend, Unset, FACT_SEPARATOR};
use crate::provider_ops::{strict_tools, Problem};

pub mod settings;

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
    Error(Problem),
}

impl ModelListState {
    /// What the list says is wrong with its provider: the fetch failed, or
    /// was never started ([`provider_problem`]). `None` while it loads, and
    /// for a provider that answered, with models or none.
    #[must_use]
    pub fn problem(&self) -> Option<&Problem> {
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
pub fn provider_problem(provider: &ProviderName, cfg: &Config, words: Frontend) -> Option<Problem> {
    if let Err(why) = providers::resolver::protocol_for(provider, cfg) {
        return Some(Problem::plain(format!("It cannot be used: {why}.")));
    }
    if !providers::resolver::api_key_missing(provider, cfg) {
        return None;
    }
    Some(Problem::plain(if cfg.keyring_unavailable() {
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
    words: Frontend,
    list: Option<&ModelListState>,
) -> Option<Problem> {
    provider_problem(provider, cfg, words)
        .or_else(|| list.and_then(ModelListState::problem).cloned())
}

/// [`problem_of`] for the list of `provider` among `lists`, which it reads.
#[must_use]
pub fn problem_in(
    lists: &[ModelList],
    provider: &ProviderName,
    cfg: &Config,
    words: Frontend,
) -> Option<Problem> {
    let list = lists.iter().find(|list| &list.provider == provider);
    let state = list.map(|list| list.state.lock().unwrap_or_else(PoisonError::into_inner));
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
    pub words: Frontend,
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
    pub fn start(provider: ProviderName, cfg: &Config, words: Frontend) -> Self {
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
        *self.state.lock().unwrap_or_else(PoisonError::into_inner) = ModelListState::Loading;
        self.fetch = spawn_models_fetch(Arc::clone(&self.state), &self.provider, cfg, self.words);
    }
}

/// Keep `lists` as `cfg` has the providers: one deleted or renamed elsewhere
/// goes, one the config gained starts its fetch, and they stay in name order.
/// `words` is the frontend's, for the lists it starts; one already there keeps
/// the words it began with.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn sync_lists(lists: &mut Vec<ModelList>, cfg: &Config, words: Frontend) {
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
    words: Frontend,
) -> Option<tokio::task::JoinHandle<()>> {
    spawn_models_fetch_within(state, provider, cfg, words, MODEL_LIST_TIMEOUT)
}

/// [`spawn_models_fetch`] with an explicit deadline, so a test can exercise the
/// timeout branch without waiting the interactive budget.
pub fn spawn_models_fetch_within(
    state: Arc<Mutex<ModelListState>>,
    provider: &ProviderName,
    cfg: &Config,
    words: Frontend,
    timeout: Duration,
) -> Option<tokio::task::JoinHandle<()>> {
    if providers::resolver::api_key_missing(provider, cfg) {
        let problem = provider_problem(provider, cfg, words)
            .unwrap_or_else(|| Problem::plain(words.no_api_key()));
        *state.lock().unwrap_or_else(PoisonError::into_inner) = ModelListState::Error(problem);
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
                ModelListState::Error(Problem::of(&error, &host, &secrets))
            }
        };
        if let Ok(mut guard) = state.lock() {
            *guard = next;
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_config_alone_says_when_a_provider_cannot_work() {
        let mut cfg = Config::default();
        let anthropic = ProviderName::anthropic();
        assert_eq!(
            provider_problem(&anthropic, &cfg, Frontend::App),
            Some(Problem::plain(Frontend::App.no_api_key())),
            "the official cloud with no key"
        );
        cfg.providers.entry(anthropic.clone()).or_default().base_url =
            Some("http://127.0.0.1:9".to_string());
        assert_eq!(
            provider_problem(&anthropic, &cfg, Frontend::App),
            None,
            "an address of its own may be keyless: its server says"
        );
        let ghost = ProviderName::new("ghost").unwrap();
        assert!(
            provider_problem(&ghost, &cfg, Frontend::App)
                .is_some_and(|why| why.summary.starts_with("It cannot be used: ")),
            "no protocol to speak"
        );
    }

    #[test]
    fn a_provider_does_not_work_by_its_config_or_by_its_list() {
        let (name, cfg) = provider_at("http://127.0.0.1:9/v1", "k");
        let down = ModelListState::Error(Problem::plain("Not reachable at 127.0.0.1:9"));
        let lists = [ModelList {
            provider: name.clone(),
            state: Arc::new(Mutex::new(down)),
            fetch: None,
            words: Frontend::App,
        }];
        assert_eq!(
            problem_in(&lists, &name, &cfg, Frontend::App),
            Some(Problem::plain("Not reachable at 127.0.0.1:9")),
            "the list says"
        );
        assert_eq!(
            problem_in(&[], &name, &cfg, Frontend::App),
            None,
            "never asked"
        );
        let loaded = ModelListState::Loaded(Vec::new());
        assert_eq!(problem_of(&name, &cfg, Frontend::App, Some(&loaded)), None);
        // The config's reason comes before the list's.
        let ghost = ProviderName::new("ghost").unwrap();
        let said = problem_of(
            &ghost,
            &cfg,
            Frontend::App,
            Some(&ModelListState::Error(Problem::plain("late"))),
        )
        .expect("a ghost cannot be used");
        assert!(said.summary.starts_with("It cannot be used: "), "{said:?}");
    }

    #[test]
    fn a_list_names_a_problem_only_when_it_failed() {
        assert_eq!(ModelListState::Loading.problem(), None);
        assert_eq!(ModelListState::Loaded(Vec::new()).problem(), None);
        let problem = Problem::plain("refused");
        assert_eq!(
            ModelListState::Error(problem.clone()).problem(),
            Some(&problem)
        );
    }

    fn provider_at(address: &str, key: &str) -> (ProviderName, Config) {
        let name = ProviderName::new("lab").unwrap();
        let mut cfg = Config::default();
        cfg.providers.insert(
            name.clone(),
            config::schema::ProviderConfig {
                protocol: Some(BackendProtocol::OpenAi),
                base_url: Some(address.to_string()),
                ..Default::default()
            },
        );
        cfg.set_resolved_key(&name, Some(key.into()));
        (name, cfg)
    }

    #[tokio::test]
    async fn a_server_that_is_down_is_a_short_line_with_the_raw_words_behind_it() {
        let key = "sk-secret-0123456789";
        // A port nothing listens on: bind, note it, let go.
        let port = {
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            listener.local_addr().unwrap().port()
        };
        let (name, cfg) = provider_at(&format!("http://127.0.0.1:{port}/v1"), key);
        let state = Arc::new(Mutex::new(ModelListState::Loading));
        spawn_models_fetch_within(
            Arc::clone(&state),
            &name,
            &cfg,
            Frontend::App,
            Duration::from_secs(10),
        )
        .expect("a key is configured, so the fetch starts")
        .await
        .expect("the fetch task completes");
        let guard = state.lock().unwrap_or_else(PoisonError::into_inner);
        let ModelListState::Error(problem) = &*guard else {
            panic!("expected an error, got {guard:?}");
        };
        assert_eq!(
            problem.summary,
            format!("Not reachable at 127.0.0.1:{port}")
        );
        let detail = problem.detail.as_deref().expect("the transport's words");
        assert!(!detail.is_empty() && !detail.contains(key), "{detail}");
    }

    #[tokio::test]
    async fn the_password_of_an_address_shows_in_neither_the_summary_nor_the_details() {
        let port = {
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            listener.local_addr().unwrap().port()
        };
        let (name, cfg) = provider_at(&format!("http://user:pw-9f3a1c@127.0.0.1:{port}/v1"), "k");
        let state = Arc::new(Mutex::new(ModelListState::Loading));
        spawn_models_fetch_within(
            Arc::clone(&state),
            &name,
            &cfg,
            Frontend::App,
            Duration::from_secs(10),
        )
        .unwrap()
        .await
        .unwrap();
        let guard = state.lock().unwrap_or_else(PoisonError::into_inner);
        let ModelListState::Error(problem) = &*guard else {
            panic!("expected an error, got {guard:?}");
        };
        assert_eq!(
            problem.summary,
            format!("Not reachable at 127.0.0.1:{port}")
        );
        let detail = problem.detail.as_deref().expect("the transport's words");
        assert!(!detail.contains("pw-9f3a1c"), "{detail}");
    }

    #[tokio::test]
    async fn a_server_that_never_answers_is_a_timeout_with_nothing_behind_it() {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((socket, _)) = listener.accept().await {
                held.push(socket);
            }
        });
        let (name, cfg) = provider_at(&format!("http://127.0.0.1:{port}"), "k");
        let state = Arc::new(Mutex::new(ModelListState::Loading));
        spawn_models_fetch_within(
            Arc::clone(&state),
            &name,
            &cfg,
            Frontend::App,
            Duration::from_millis(120),
        )
        .unwrap()
        .await
        .unwrap();
        let guard = state.lock().unwrap_or_else(PoisonError::into_inner);
        let ModelListState::Error(problem) = &*guard else {
            panic!("expected an error, got {guard:?}");
        };
        assert_eq!(
            problem.summary,
            format!("No answer from 127.0.0.1:{port} after 120 ms")
        );
        assert_eq!(problem.detail, None);
    }

    #[test]
    fn a_provider_with_no_key_never_starts_its_fetch_and_says_why() {
        let cfg = Config::default();
        let state = Arc::new(Mutex::new(ModelListState::Loading));
        assert!(spawn_models_fetch_within(
            Arc::clone(&state),
            &ProviderName::anthropic(),
            &cfg,
            Frontend::App,
            Duration::from_secs(1),
        )
        .is_none());
        assert_eq!(
            *state.lock().unwrap(),
            ModelListState::Error(Problem::plain(Frontend::App.no_api_key()))
        );
    }
}
