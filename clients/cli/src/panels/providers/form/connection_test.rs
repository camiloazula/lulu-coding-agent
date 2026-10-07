//! `Test connection` (§9.12): the form asks the server for its models, with
//! the key and address as the form has them, and says what came back.
//!
//! It runs as a task of its own, so the screen goes on drawing and answering
//! keys, and it takes no pending slot: it changes nothing, so it waits for no
//! other operation and none waits for it. The task writes its answer into
//! shared state that the form reads each time its rows are read again (the way
//! the Model tab's model list does), and it is aborted when the form is left,
//! when anything it asked about changes, or when another test replaces it. A
//! second `enter` while one runs is ignored.
//!
//! The key goes to the address the form has and to no other. A new provider
//! sends the key typed for it; with none typed, the key a provider of that name
//! already holds goes only when the draft's address is the one that key was
//! saved for (`Config::key_for_route`). An existing provider has no unsaved
//! fields (each is saved on `enter`), so it asks with what it has saved. The
//! words never hold the key (`providers::probe`), and a server's own words are
//! untrusted: they are stripped of what a terminal would obey, put on one line
//! and cut.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use agent::config::{BackendProtocol, Config, ProviderName};
use agent::credentials::{ExposeSecret, SecretString};
use agent::providers::{probe_models, ProbeError, ProbeTarget};

use super::{Mode, ProviderForm, TEST_CONNECTION};
use crate::format::{models, FACT_SEPARATOR};
use crate::panels::sheet::Row;
use crate::panels::PanelAction;

/// How long a test waits for the server.
const TIMEOUT: Duration = Duration::from_secs(10);

/// The value column of the row while the test runs.
pub(crate) const TESTING: &str = "testing…";

/// The widest the answer is shown: a server's words are cut to this.
const WIDEST: usize = 100;

/// What a finished test says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// One line, safe to print.
    pub(crate) words: String,
    /// The server listed its models.
    pub(crate) reachable: bool,
}

#[derive(Debug)]
enum State {
    Running,
    Done(Outcome),
}

/// A test in flight, or finished and not yet replaced. The task is aborted
/// when this goes.
#[derive(Debug)]
struct Run {
    state: Arc<Mutex<State>>,
    /// `None` only for an answer put in by hand (a golden screen's).
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Run {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

impl Run {
    /// Where the test stands. A task that ended without an answer (it
    /// panicked) is a failure, not a `testing…` that never ends.
    fn outcome(&self) -> Option<Outcome> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let ended = self
            .task
            .as_ref()
            .is_some_and(tokio::task::JoinHandle::is_finished);
        if matches!(*state, State::Running) && ended {
            *state = State::Done(Outcome {
                words: "the test ended without an answer".to_string(),
                reachable: false,
            });
        }
        match &*state {
            State::Running => None,
            State::Done(outcome) => Some(outcome.clone()),
        }
    }
}

/// The form's connection test: at most one, and how long it may take.
#[derive(Debug)]
pub(super) struct Test {
    run: Option<Run>,
    timeout: Duration,
}

impl Default for Test {
    fn default() -> Self {
        Self {
            run: None,
            timeout: TIMEOUT,
        }
    }
}

impl Test {
    /// Drop the test and its answer: what it asked about changed, or the form
    /// is done with it.
    pub(super) fn forget(&mut self) {
        self.run = None;
    }

    fn running(&self) -> bool {
        self.run.as_ref().is_some_and(|run| run.outcome().is_none())
    }

    /// Show the test on its row: `testing…` while it runs, the answer on the
    /// detail line after.
    pub(super) fn show(&self, rows: &mut [Row]) {
        let Some(row) = rows.iter_mut().find(|row| row.id == TEST_CONNECTION) else {
            return;
        };
        let Some(run) = &self.run else {
            return;
        };
        match run.outcome() {
            None => {
                row.aside = TESTING.to_string();
                row.detail = "Asking the server for its models…".to_string();
            }
            Some(outcome) => {
                row.failed = !outcome.reachable;
                row.detail = outcome.words;
            }
        }
    }

    /// A test in the state a golden screen draws: waiting (`None`), or
    /// answered with these words.
    #[cfg(test)]
    pub(super) fn standing_at(answer: Option<Outcome>) -> Self {
        let state = Arc::new(Mutex::new(answer.map_or(State::Running, State::Done)));
        Self {
            run: Some(Run { state, task: None }),
            timeout: TIMEOUT,
        }
    }

    #[cfg(test)]
    pub(super) fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

/// What a test asks, owned by its task.
struct Request {
    provider: ProviderName,
    protocol: BackendProtocol,
    base_url: Option<String>,
    allow_insecure_http: bool,
    key: Option<SecretString>,
}

impl ProviderForm {
    /// `enter` on `Test connection`: start a test, unless one runs. A form
    /// that cannot say yet where to ask says what is missing.
    pub(super) fn run_test(&mut self, cfg: &Config) -> PanelAction {
        if self.test.running() {
            return PanelAction::None;
        }
        let request = match self.test_request(cfg) {
            Ok(request) => request,
            Err(words) => return PanelAction::Message(words),
        };
        let timeout = self.test.timeout;
        let state = Arc::new(Mutex::new(State::Running));
        let answer = Arc::clone(&state);
        // What the words must not hold, kept to take out of them again after
        // they are made printable.
        let secrets: Vec<String> = request
            .key
            .iter()
            .map(|key| key.expose_secret().to_string())
            .collect();
        let task = tokio::spawn(async move {
            let outcome = describe(
                probe_models(
                    ProbeTarget {
                        provider: &request.provider,
                        protocol: request.protocol,
                        base_url: request.base_url.as_deref(),
                        allow_insecure_http: request.allow_insecure_http,
                        api_key: request.key,
                    },
                    timeout,
                )
                .await,
                &secrets,
            );
            *answer.lock().unwrap_or_else(PoisonError::into_inner) = State::Done(outcome);
        });
        self.test.run = Some(Run {
            state,
            task: Some(task),
        });
        PanelAction::None
    }

    /// Where to ask and with what, from the draft or from the config.
    fn test_request(&self, cfg: &Config) -> Result<Request, String> {
        let (provider, protocol, base_url, typed, allow_insecure_http) = match &self.mode {
            Mode::New(draft) => {
                let provider = draft
                    .name
                    .clone()
                    .or_else(|| ProviderName::new("new provider").ok())
                    .ok_or_else(|| "Name the provider first.".to_string())?;
                // The engine's usual address stands in for one not typed.
                let base_url = draft.base_url.clone().or_else(|| {
                    draft
                        .engine
                        .named()
                        .and_then(|engine| {
                            agent::providers::engine::preset_base_url(engine, draft.protocol)
                        })
                        .map(str::to_string)
                });
                if base_url.is_none() && provider.legacy_protocol() != Some(draft.protocol) {
                    return Err("Set a base URL first: there is no server to ask yet.".to_string());
                }
                let typed = draft
                    .key
                    .as_ref()
                    .map(|key| SecretString::from(key.expose_secret().to_string()));
                // A draft has no section to opt in with, whatever provider of
                // that name the config holds.
                (provider, draft.protocol, base_url, typed, false)
            }
            Mode::Edit(provider) => {
                let protocol = cfg
                    .protocol_of(provider)
                    .ok_or_else(|| format!("{provider} has no protocol: choose one first."))?;
                (
                    provider.clone(),
                    protocol,
                    cfg.provider_base_url(provider),
                    None,
                    cfg.allow_insecure_http(provider),
                )
            }
        };
        // A key typed for this form goes to its address. Otherwise the key the
        // provider holds goes only where it was saved for.
        let key = typed.or_else(|| cfg.key_for_route(&provider, protocol, base_url.as_deref()));
        Ok(Request {
            provider,
            protocol,
            base_url,
            allow_insecure_http,
            key,
        })
    }
}

/// What the row says of a probe's answer; `secrets` never show in it.
fn describe(result: Result<Vec<String>, ProbeError>, secrets: &[String]) -> Outcome {
    match result {
        Ok(ids) => Outcome {
            words: format!("reachable{FACT_SEPARATOR}{}", models(ids.len())),
            reachable: true,
        },
        Err(error) => Outcome {
            words: shown(&error.to_string(), secrets),
            reachable: false,
        },
    }
}

/// `words` as one printable line, cut to [`WIDEST`], without `secrets`. They
/// are taken out last of the clean-up: a server that echoes a key with a
/// control or zero-width character inside it (which the probe's own scrub does
/// not match) would otherwise have the key whole again once those are stripped.
fn shown(words: &str, secrets: &[String]) -> String {
    let clean = crate::sanitize::sanitize_text(words);
    let line = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = secrets
        .iter()
        .filter(|secret| !secret.is_empty())
        .fold(line, |line, secret| line.replace(secret, "…"));
    crate::ui_text::truncate_to_width(&line, WIDEST)
}

#[cfg(test)]
impl ProviderForm {
    /// The form with its test standing as a golden screen draws it: waiting
    /// (`None`), or answered with `words`, `reachable` or not.
    pub(crate) fn with_test_standing_at(mut self, answer: Option<(&str, bool)>) -> Self {
        self.test = Test::standing_at(answer.map(|(words, reachable)| Outcome {
            words: words.to_string(),
            reachable,
        }));
        self
    }
}

#[cfg(test)]
mod tests;
