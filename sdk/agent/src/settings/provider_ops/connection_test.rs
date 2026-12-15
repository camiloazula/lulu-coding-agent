//! `Test connection` (§9.12): a form asks the server for its models, with
//! the key and address as the form has them, and says what came back.
//!
//! It runs as a task of its own, so the screen goes on drawing and answering
//! input, and it takes no pending slot: it changes nothing, so it waits for no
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

use std::sync::{Arc, Mutex};
use std::time::Duration;

use capabilities_core::sanitize_text;
use capabilities_core::RecoverPoisonedLock;
use config::{BackendProtocol, Config, ProviderName};
use providers::probe::secrets_of;
use providers::resolver::endpoint_host;
use providers::{probe_models, ProbeError, ProbeTarget};

use super::{NewProvider, ProviderProblem};
use crate::credentials::{ExposeSecret, SecretString};
use crate::present::text::truncate_to_width;
use crate::present::{models, FACT_SEPARATOR};

/// How long a test waits for the server.
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// The value column of the row while the test runs.
pub const TESTING: &str = "testing…";

/// The detail line of the row while the test runs.
pub const ASKING: &str = "Asking the server for its models…";

/// The widest the answer is shown: a server's words are cut to this.
pub const WIDEST: usize = 100;

/// What a finished test says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestVerdict {
    /// One line, safe to print.
    pub words: String,
    /// The server listed its models.
    pub reachable: bool,
    /// What is wrong, when the test failed: a short line and the raw words
    /// behind it, for a frontend that shows a pill and the details on demand
    /// instead of `words`. `None` when the server answered.
    pub problem: Option<ProviderProblem>,
}

#[derive(Debug)]
enum TestState {
    Running,
    Done(TestVerdict),
}

/// A test in flight, or finished and not yet replaced. The task is aborted
/// when this goes.
#[derive(Debug)]
struct TestRun {
    state: Arc<Mutex<TestState>>,
    /// `None` only for an answer put in by hand (a golden screen's).
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for TestRun {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

impl TestRun {
    /// Where the test stands. A task that ended without an answer (it
    /// panicked) is a failure, not a `testing…` that never ends.
    fn outcome(&self) -> Option<TestVerdict> {
        let mut state = self.state.lock().recover_poisoned();
        let ended = self
            .task
            .as_ref()
            .is_some_and(tokio::task::JoinHandle::is_finished);
        if matches!(*state, TestState::Running) && ended {
            let words = "the test ended without an answer";
            *state = TestState::Done(TestVerdict {
                words: words.to_string(),
                reachable: false,
                problem: Some(ProviderProblem::plain(words)),
            });
        }
        match &*state {
            TestState::Running => None,
            TestState::Done(outcome) => Some(outcome.clone()),
        }
    }
}

/// Where a test stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionTestStanding {
    /// No test was started, or it was forgotten.
    Idle,
    /// The server is being asked.
    Asking,
    /// The server answered.
    Answered(TestVerdict),
}

/// A form's connection test: at most one, and how long it may take.
#[derive(Debug)]
pub struct Test {
    run: Option<TestRun>,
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
    pub fn forget(&mut self) {
        self.run = None;
    }

    /// Whether the server is being asked now.
    pub fn running(&self) -> bool {
        self.run.as_ref().is_some_and(|run| run.outcome().is_none())
    }

    /// Where the test stands: what a form shows on its row.
    pub fn standing(&self) -> ConnectionTestStanding {
        match self.run.as_ref().map(TestRun::outcome) {
            None => ConnectionTestStanding::Idle,
            Some(None) => ConnectionTestStanding::Asking,
            Some(Some(outcome)) => ConnectionTestStanding::Answered(outcome),
        }
    }

    /// Start asking, as a task of its own (it needs a running tokio runtime).
    /// The words never hold the key (`providers::probe`), and a server's own
    /// words are untrusted: they are stripped of what a terminal would obey,
    /// put on one line and cut.
    pub fn begin(&mut self, request: TestRequest) {
        let timeout = self.timeout;
        let state = Arc::new(Mutex::new(TestState::Running));
        let answer = Arc::clone(&state);
        // What the words must not hold, kept to take out of them again after
        // they are made printable.
        let secrets = secrets_of(request.key.as_ref(), request.base_url.as_deref());
        let host = endpoint_host(request.protocol, request.base_url.as_deref());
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
                &host,
                &secrets,
            );
            *answer.lock().recover_poisoned() = TestState::Done(outcome);
        });
        self.run = Some(TestRun {
            state,
            task: Some(task),
        });
    }

    /// A test in the state a golden screen draws: waiting (`None`), or
    /// answered with these words.
    #[cfg(any(test, feature = "test-support"))]
    pub fn standing_at(answer: Option<TestVerdict>) -> Self {
        let state = Arc::new(Mutex::new(
            answer.map_or(TestState::Running, TestState::Done),
        ));
        Self {
            run: Some(TestRun { state, task: None }),
            timeout: TIMEOUT,
        }
    }

    /// Stop the task as if it had died without an answer (a panic would do the
    /// same).
    #[cfg(any(test, feature = "test-support"))]
    pub fn abort_task(&self) {
        if let Some(task) = self.run.as_ref().and_then(|run| run.task.as_ref()) {
            task.abort();
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

/// What a test asks, owned by its task.
///
/// The key goes to the address the form has and to no other. A new provider
/// sends the key typed for it; with none typed, the key a provider of that name
/// already holds goes only when the draft's address is the one that key was
/// saved for (`Config::key_for_route`). An existing provider has no unsaved
/// fields (each is saved on `enter`), so it asks with what it has saved.
pub struct TestRequest {
    provider: ProviderName,
    protocol: BackendProtocol,
    base_url: Option<String>,
    allow_insecure_http: bool,
    key: Option<SecretString>,
}

impl TestRequest {
    /// Where to ask and with what, for a provider that does not exist yet. A
    /// draft that cannot say yet where to ask says what is missing.
    pub fn for_draft(draft: &NewProvider, cfg: &Config) -> Result<Self, String> {
        let provider = draft
            .name
            .clone()
            .or_else(|| ProviderName::new("new provider").ok())
            .ok_or_else(|| "Name the provider first.".to_string())?;
        // The engine's usual address stands in for one not typed.
        let base_url = draft.address();
        if base_url.is_none() && provider.legacy_protocol() != Some(draft.protocol) {
            return Err("Set a base URL first: there is no server to ask yet.".to_string());
        }
        let typed = draft
            .key
            .as_ref()
            .map(|key| SecretString::from(key.expose_secret().to_string()));
        // A draft has no section to opt in with, whatever provider of
        // that name the config holds.
        Ok(Self::keyed(
            provider,
            draft.protocol,
            base_url,
            typed,
            false,
            cfg,
        ))
    }

    /// Where to ask and with what, for the configured `provider`.
    pub fn for_provider(provider: &ProviderName, cfg: &Config) -> Result<Self, String> {
        let protocol = cfg
            .protocol_of(provider)
            .ok_or_else(|| format!("{provider} has no protocol: choose one first."))?;
        Ok(Self::keyed(
            provider.clone(),
            protocol,
            cfg.provider_base_url(provider),
            None,
            cfg.allow_insecure_http(provider),
            cfg,
        ))
    }

    fn keyed(
        provider: ProviderName,
        protocol: BackendProtocol,
        base_url: Option<String>,
        typed: Option<SecretString>,
        allow_insecure_http: bool,
        cfg: &Config,
    ) -> Self {
        // A key typed for this form goes to its address. Otherwise the key the
        // provider holds goes only where it was saved for.
        let key = typed.or_else(|| cfg.key_for_route(&provider, protocol, base_url.as_deref()));
        Self {
            provider,
            protocol,
            base_url,
            allow_insecure_http,
            key,
        }
    }
}

/// What the row says of a probe's answer from the server at `host`; `secrets`
/// never show in it.
fn describe(
    result: Result<Vec<String>, ProbeError>,
    host: &str,
    secrets: &[String],
) -> TestVerdict {
    match result {
        Ok(ids) => TestVerdict {
            words: format!("reachable{FACT_SEPARATOR}{}", models(ids.len())),
            reachable: true,
            problem: None,
        },
        Err(error) => TestVerdict {
            words: shown(&error.to_string(), secrets),
            reachable: false,
            problem: Some(ProviderProblem::of(&error, host, secrets)),
        },
    }
}

/// `words` as one printable line, cut to [`WIDEST`], without `secrets`. They
/// are taken out last of the clean-up: a server that echoes a key with a
/// control or zero-width character inside it (which the probe's own scrub does
/// not match) would otherwise have the key whole again once those are stripped.
fn shown(words: &str, secrets: &[String]) -> String {
    let clean = sanitize_text(words);
    let line = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = secrets
        .iter()
        .filter(|secret| !secret.is_empty())
        .fold(line, |line, secret| line.replace(secret, "…"));
    truncate_to_width(&line, WIDEST)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_test_has_a_problem_and_a_reachable_one_has_none() {
        let key = "sk-secret-0123456789".to_string();
        let down = describe(
            Err(ProbeError::Unreachable(format!("refused, sent {key}"))),
            "h:9090",
            std::slice::from_ref(&key),
        );
        assert!(!down.reachable);
        assert!(down.words.starts_with("could not connect: "), "{down:?}");
        assert!(!down.words.contains(&key), "{down:?}");
        let problem = down.problem.expect("a failure says what is wrong");
        assert_eq!(problem.summary, "Not reachable at h:9090");
        let detail = problem.detail.expect("the transport's words");
        assert!(detail.starts_with("refused, sent"), "{detail}");
        assert!(!detail.contains(&key), "{detail}");

        let up = describe(Ok(vec!["a".into(), "b".into()]), "h", &[]);
        assert!(up.reachable);
        assert_eq!(up.problem, None);

        let wrong = describe(
            Err(ProbeError::AuthRefused {
                status: 401,
                key_sent: true,
            }),
            "h",
            &[],
        );
        assert_eq!(
            wrong.problem,
            Some(ProviderProblem::plain("The key was refused (401)"))
        );
    }
}
