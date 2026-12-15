//! `Test connection` against loopback servers: what the form sends and to
//! whom, the words it shows, and that it stops when it should.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::super::{ProviderForm, API_KEY, BASE_URL, NAME, TEST_CONNECTION};
use super::*;
use crate::panels::sheet::SheetEvent;
use agent::config::schema::ProviderConfig;
use agent::config::{BackendProtocol, ProviderName};
use agent::config_writer::ConfigWriter;
use agent::provider_form::FormSubject;
use agent::provider_ops::connection_test::{
    ConnectionTestStanding, Test, TestVerdict, TIMEOUT, WIDEST,
};
use agent::providers::ProbeError;
use std::sync::Mutex;

const TYPED: &str = "typed-key-0123456789";
const STORED: &str = "stored-key-9876543210";
/// A wait that only a hung test reaches.
const DEADLINE: Duration = Duration::from_secs(10);

#[derive(Clone, Debug)]
struct Seen {
    path: String,
    credentials: Vec<(String, String)>,
}

struct Server {
    /// `http://127.0.0.1:port`
    root: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Server {
    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    /// The root under another name for the same machine: another host to a
    /// client.
    fn alias(&self) -> String {
        self.root.replace("127.0.0.1", "localhost")
    }
}

/// A loopback server answering each request with whatever `reply` makes of it.
async fn serve<F>(reply: F) -> Server
where
    F: Fn(&Seen) -> String + Send + Sync + 'static,
{
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let reply = Arc::new(reply);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let (log, reply) = (Arc::clone(&log), Arc::clone(&reply));
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut buffer = [0_u8; 4096];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    match socket.read(&mut buffer).await {
                        Ok(0) | Err(_) => return,
                        Ok(read) => request.extend_from_slice(&buffer[..read]),
                    }
                }
                let text = String::from_utf8_lossy(&request).to_string();
                let mut lines = text.lines();
                let path = lines
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or_default()
                    .to_string();
                let credentials = lines
                    .filter_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        let name = name.trim().to_ascii_lowercase();
                        (name == "authorization" || name == "x-api-key")
                            .then(|| (name, value.trim().to_string()))
                    })
                    .collect();
                let seen = Seen { path, credentials };
                let answer = reply(&seen);
                log.lock().unwrap().push(seen);
                let _ = socket.write_all(answer.as_bytes()).await;
            });
        }
    });
    Server {
        root: format!("http://{address}"),
        seen,
    }
}

fn json(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn model_list(count: usize) -> String {
    let data: Vec<String> = (0..count).map(|n| format!(r#"{{"id":"m{n}"}}"#)).collect();
    json("200 OK", &format!(r#"{{"data":[{}]}}"#, data.join(",")))
}

/// A server that takes connections and says nothing, counting the ones it took
/// and the ones the client hung up on.
struct Silent {
    root: String,
    accepted: Arc<AtomicUsize>,
    hung_up: Arc<AtomicUsize>,
}

async fn silent() -> Silent {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let (accepted, hung_up) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (took, left) = (Arc::clone(&accepted), Arc::clone(&hung_up));
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            took.fetch_add(1, Ordering::SeqCst);
            let left = Arc::clone(&left);
            tokio::spawn(async move {
                let mut buffer = [0_u8; 4096];
                // Read until the client closes the connection.
                while matches!(socket.read(&mut buffer).await, Ok(read) if read > 0) {}
                left.fetch_add(1, Ordering::SeqCst);
            });
        }
    });
    Silent {
        root: format!("http://{address}"),
        accepted,
        hung_up,
    }
}

async fn until(what: &str, condition: impl Fn() -> bool) {
    tokio::time::timeout(DEADLINE, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("waited for {what}"));
}

/// A form and the config it is open over.
struct Harness {
    form: ProviderForm,
    cfg: Arc<Config>,
    global: Arc<Config>,
    writer: ConfigWriter,
}

impl Harness {
    fn over(cfg: Config, form: impl FnOnce(&Config) -> ProviderForm) -> Self {
        let form = form(&cfg);
        let cfg = Arc::new(cfg);
        Self {
            form,
            global: Arc::clone(&cfg),
            cfg,
            writer: ConfigWriter::test_sink(),
        }
    }

    /// A new provider named `name`, its address and key typed.
    fn typed(name: &str, address: &str, key: Option<&str>) -> Self {
        Self::typed_over(Config::default(), name, address, key)
    }

    fn typed_over(cfg: Config, name: &str, address: &str, key: Option<&str>) -> Self {
        let mut harness = Self::over(cfg, ProviderForm::new_provider);
        harness.save(NAME, name);
        harness.save(BASE_URL, address);
        if let Some(key) = key {
            harness.save(API_KEY, key);
        }
        harness
    }

    fn save(&mut self, row: &str, value: &str) -> PanelAction {
        self.event(SheetEvent::Save {
            row: row.to_string(),
            value: value.to_string(),
        })
    }

    fn event(&mut self, event: SheetEvent) -> PanelAction {
        self.form
            .answer(event, &mut self.cfg, &mut self.global, &self.writer)
            .action
    }

    fn press_test(&mut self) -> PanelAction {
        self.event(SheetEvent::Run(TEST_CONNECTION.to_string()))
    }

    fn row(&self) -> Row {
        self.form
            .sheet()
            .rows()
            .iter()
            .find(|row| row.id == TEST_CONNECTION)
            .expect("the form has a Test connection row")
            .clone()
    }

    /// Wait for the test's answer and give the row it shows.
    async fn answered(&mut self) -> Row {
        assert_ne!(
            self.form.model.test.standing(),
            ConnectionTestStanding::Idle,
            "a test was started"
        );
        until("the test's answer", || {
            matches!(
                self.form.model.test.standing(),
                ConnectionTestStanding::Answered(_)
            )
        })
        .await;
        self.form.refresh(&self.cfg);
        self.row()
    }

    async fn tested(&mut self) -> Row {
        assert!(matches!(self.press_test(), PanelAction::None));
        self.answered().await
    }
}

fn credentials(seen: &[Seen]) -> Vec<(String, String)> {
    seen.iter()
        .flat_map(|request| request.credentials.clone())
        .collect()
}

fn bearer(key: &str) -> (String, String) {
    ("authorization".to_string(), format!("Bearer {key}"))
}

#[tokio::test]
async fn the_row_sits_after_engine_and_before_the_end_of_both_forms() {
    let new = ProviderForm::new_provider(&Config::default());
    let ids: Vec<String> = new.sheet().rows().iter().map(|r| r.id.clone()).collect();
    let at = ids.iter().position(|id| id == TEST_CONNECTION).unwrap();
    assert_eq!(ids[at - 1], "engine");
    assert_eq!(ids[at + 1], "create");

    let mut cfg = Config::default();
    cfg.providers.insert(
        ProviderName::new("local").unwrap(),
        ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some("http://127.0.0.1:1/v1".to_string()),
            ..Default::default()
        },
    );
    let edit = ProviderForm::edit(ProviderName::new("local").unwrap(), &cfg);
    let ids: Vec<String> = edit.sheet().rows().iter().map(|r| r.id.clone()).collect();
    let at = ids.iter().position(|id| id == TEST_CONNECTION).unwrap();
    assert_eq!(ids[at - 1], "engine");
    assert_eq!(ids[at + 1], "delete");
}

#[tokio::test]
async fn a_new_provider_tests_its_typed_key_at_its_typed_address_and_saves_nothing() {
    let server = serve(|_| model_list(12)).await;
    let mut harness = Harness::typed("Typed", &format!("{}/v1", server.root), Some(TYPED));
    assert!(matches!(harness.press_test(), PanelAction::None));
    // The task has not run yet: the row says it is testing.
    harness.form.refresh(&harness.cfg);
    assert_eq!(harness.row().aside, TESTING);
    assert!(!format!("{:?}", harness.form).contains(TYPED));

    let row = harness.answered().await;
    assert_eq!(row.detail, "reachable · 12 models");
    assert!(!row.failed);
    assert!(row.aside.is_empty());
    // The typed key went, and nothing else did.
    let seen = server.seen();
    assert!(seen[0].path.ends_with("/v1/models"), "{}", seen[0].path);
    assert!(seen
        .iter()
        .all(|request| request.credentials == [bearer(TYPED)]));
    // Nothing was saved: not the provider, not a key.
    assert!(harness.cfg.providers.is_empty());
    assert!(harness.global.providers.is_empty());
    assert!(harness.cfg.resolved_keys.is_empty());
}

#[tokio::test]
async fn a_refused_key_says_so_in_err_and_never_shows_the_key() {
    let server = serve(|request| {
        let echoed = request.credentials.first().map(|(_, v)| v.clone());
        json(
            "401 Unauthorized",
            &format!(
                r#"{{"error":{{"message":"bad key {}"}}}}"#,
                echoed.unwrap_or_default()
            ),
        )
    })
    .await;
    let mut harness = Harness::typed("Typed", &format!("{}/v1", server.root), Some(TYPED));
    let row = harness.tested().await;
    assert_eq!(row.detail, "401: the key was refused");
    assert!(row.failed);
    assert!(!row.detail.contains(TYPED));
}

#[tokio::test]
async fn a_server_that_is_not_there_says_it_could_not_connect() {
    // A port nothing listens on: bind, note it, drop.
    let gone = {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    };
    let mut harness = Harness::typed("Typed", &format!("{gone}/v1"), Some(TYPED));
    let row = harness.tested().await;
    assert!(
        row.detail.starts_with("could not connect: "),
        "{}",
        row.detail
    );
    assert!(row.failed);
    assert!(!row.detail.contains(TYPED));
}

#[tokio::test]
async fn a_server_that_never_answers_times_out_at_the_forms_limit() {
    let silent = silent().await;
    let mut harness = Harness::typed("Typed", &format!("{}/v1", silent.root), Some(TYPED));
    harness.form.model.test =
        std::mem::take(&mut harness.form.model.test).with_timeout(Duration::from_millis(100));
    let row = harness.tested().await;
    assert_eq!(row.detail, "timed out after 100 ms");
    assert!(row.failed);
    // The real limit is the one the design says.
    assert_eq!(
        ProbeError::TimedOut(TIMEOUT).to_string(),
        "timed out after 10 s"
    );
}

#[tokio::test]
async fn a_second_press_while_it_runs_is_ignored() {
    let silent = silent().await;
    let mut harness = Harness::typed("Typed", &format!("{}/v1", silent.root), Some(TYPED));
    harness.press_test();
    until("the request to arrive", || {
        silent.accepted.load(Ordering::SeqCst) == 1
    })
    .await;
    // Pressed again while it waits: no second request, and the first goes on.
    assert!(matches!(harness.press_test(), PanelAction::None));
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(silent.accepted.load(Ordering::SeqCst), 1);
    assert_eq!(silent.hung_up.load(Ordering::SeqCst), 0);
    harness.form.refresh(&harness.cfg);
    assert_eq!(harness.row().aside, TESTING);
}

#[tokio::test]
async fn leaving_the_form_stops_the_test() {
    let silent = silent().await;
    let mut harness = Harness::typed("Typed", &format!("{}/v1", silent.root), Some(TYPED));
    // A limit far past the wait below: only the abort can close it in time.
    harness.form.model.test =
        std::mem::take(&mut harness.form.model.test).with_timeout(Duration::from_mins(5));
    harness.press_test();
    until("the request to arrive", || {
        silent.accepted.load(Ordering::SeqCst) == 1
    })
    .await;
    drop(harness);
    // The task was aborted, so the connection is closed: the server sees it.
    until("the connection to close", || {
        silent.hung_up.load(Ordering::SeqCst) == 1
    })
    .await;
}

#[tokio::test]
async fn changing_what_it_asked_about_drops_its_answer() {
    let server = serve(|_| model_list(2)).await;
    let mut harness = Harness::typed("Typed", &format!("{}/v1", server.root), Some(TYPED));
    assert_eq!(harness.tested().await.detail, "reachable · 2 models");
    harness.save(BASE_URL, &format!("{}/v1", server.alias()));
    harness.form.refresh(&harness.cfg);
    let row = harness.row();
    assert!(row.detail.starts_with("Asks the server"), "{}", row.detail);
    assert!(!row.failed);
}

#[tokio::test]
async fn a_typed_address_never_gets_the_key_held_for_another() {
    let server = serve(|_| model_list(1)).await;
    let address = format!("{}/v1", server.root);
    // `openai` holds a key for its own cloud (no section: the legacy name).
    let mut cfg = Config::default();
    cfg.set_resolved_key(&ProviderName::openai(), Some(STORED.to_string().into()));

    // Nothing typed but an address: the held key stays home.
    let mut harness = Harness::typed_over(cfg.clone(), "openai", &address, None);
    assert_eq!(harness.tested().await.detail, "reachable · 1 model");
    assert!(credentials(&server.seen()).is_empty());

    // A key typed goes, and the held one still does not.
    let mut harness = Harness::typed_over(cfg, "openai", &address, Some(TYPED));
    assert_eq!(harness.tested().await.detail, "reachable · 1 model");
    let sent = credentials(&server.seen());
    assert!(sent.contains(&bearer(TYPED)));
    assert!(!sent.contains(&bearer(STORED)), "{sent:?}");
}

#[tokio::test]
async fn an_existing_provider_is_tested_with_its_own_key_at_its_own_address() {
    let server = serve(|_| model_list(3)).await;
    let name = ProviderName::new("Local").unwrap();
    let mut cfg = Config::default();
    cfg.providers.insert(
        name.clone(),
        ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some(format!("{}/v1", server.root)),
            has_keyring_secret: true,
            ..Default::default()
        },
    );
    cfg.set_resolved_key(&name, Some(STORED.to_string().into()));
    let mut harness = Harness::over(cfg, |cfg| ProviderForm::edit(name.clone(), cfg));
    assert_eq!(harness.tested().await.detail, "reachable · 3 models");
    let sent = credentials(&server.seen());
    assert!(!sent.is_empty());
    assert!(sent.iter().all(|credential| *credential == bearer(STORED)));
}

#[tokio::test]
async fn a_redirect_to_another_host_is_not_followed_with_the_key() {
    let other = serve(|_| model_list(9)).await;
    let target = format!("{}/v1/models", other.alias());
    let server = serve(move |_| {
        format!("HTTP/1.1 302 Found\r\nlocation: {target}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
    })
    .await;
    let mut harness = Harness::typed("Typed", &format!("{}/v1", server.root), Some(TYPED));
    let row = harness.tested().await;
    assert_eq!(
        row.detail,
        "the server redirected the request to another host or port, down to http or in a loop; not followed"
    );
    assert!(row.failed);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(other.seen().is_empty(), "the other host was asked");
}

#[tokio::test]
async fn a_servers_words_are_stripped_put_on_one_line_and_cut() {
    let hostile = format!(
        "\u{1b}]0;owned\u{7}line one\nline two {TYPED} \u{1b}[2J{}",
        "x".repeat(400)
    );
    let server = serve(move |_| {
        let body = serde_json::json!({ "error": { "message": hostile } }).to_string();
        json("404 Not Found", &body)
    })
    .await;
    let mut harness = Harness::typed("Typed", &format!("{}/v1", server.root), Some(TYPED));
    let row = harness.tested().await;
    let words = row.detail;
    assert!(
        !words.contains('\u{1b}') && !words.contains('\u{7}'),
        "{words:?}"
    );
    assert!(!words.contains('\n'), "{words:?}");
    assert!(!words.contains(TYPED), "{words:?}");
    assert!(words.contains("line one line two …"), "{words:?}");
    assert!(crate::ui_text::display_width(&words) <= WIDEST, "{words:?}");
    assert!(words.ends_with('…'));
}

#[tokio::test]
async fn a_form_with_nowhere_to_ask_says_what_is_missing() {
    let mut harness = Harness::over(Config::default(), ProviderForm::new_provider);
    match harness.press_test() {
        PanelAction::Message(words) => assert!(words.contains("base URL"), "{words}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        harness.form.model.test.standing(),
        ConnectionTestStanding::Idle
    );
}

#[tokio::test]
async fn a_task_that_ended_without_an_answer_is_a_failure_not_a_wait_without_end() {
    let silent = silent().await;
    let mut harness = Harness::typed("Typed", &format!("{}/v1", silent.root), Some(TYPED));
    harness.press_test();
    // The task dies without writing anything (a panic would do the same).
    harness.form.model.test.abort_task();
    let row = harness.answered().await;
    assert_eq!(row.detail, "the test ended without an answer");
    assert!(row.failed);
}

#[test]
fn an_answer_put_in_by_hand_shows_like_a_real_one() {
    let mut form = ProviderForm::new_provider(&Config::default());
    form.model.test = Test::standing_at(Some(TestVerdict {
        words: "reachable · 12 models".to_string(),
        reachable: true,
        problem: None,
    }));
    form.refresh(&Config::default());
    let row = form
        .sheet()
        .rows()
        .iter()
        .find(|row| row.id == TEST_CONNECTION)
        .unwrap();
    assert_eq!(row.detail, "reachable · 12 models");
}

#[tokio::test]
async fn a_key_written_for_the_provider_drops_an_answer_given_for_the_old_one() {
    use crate::panels::providers::KeyJobEnd;

    let server = serve(|_| model_list(2)).await;
    let name = ProviderName::new("Local").unwrap();
    let mut cfg = Config::default();
    cfg.providers.insert(
        name.clone(),
        ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some(format!("{}/v1", server.root)),
            ..Default::default()
        },
    );
    let mut harness = Harness::over(cfg, |cfg| ProviderForm::edit(name.clone(), cfg));
    assert_eq!(harness.tested().await.detail, "reachable · 2 models");
    harness.form.settle(&KeyJobEnd::new(name, true, false));
    harness.form.refresh(&harness.cfg);
    assert!(harness.row().detail.starts_with("Asks the server"));
}

#[tokio::test]
async fn a_key_echoed_with_a_zero_width_character_inside_is_still_taken_out() {
    // The probe's scrub looks for the key as typed; stripping the control
    // characters afterwards would put it back together.
    let split = format!("{}\u{200b}\u{1b}{}", &TYPED[..8], &TYPED[8..]);
    let server = serve(move |_| {
        let body = serde_json::json!({ "error": { "message": format!("no route for {split}") } });
        json("404 Not Found", &body.to_string())
    })
    .await;
    let mut harness = Harness::typed("Typed", &format!("{}/v1", server.root), Some(TYPED));
    let words = harness.tested().await.detail;
    assert!(words.contains("no route for …"), "{words:?}");
    assert!(!words.contains(TYPED), "{words:?}");
    assert!(!words.contains(&TYPED[..8]), "{words:?}");
}

#[tokio::test]
async fn a_draft_never_borrows_the_opt_in_of_a_provider_with_its_name() {
    // The name cannot be typed in while a provider has it, but the draft is
    // asked with its own opt-in (none) all the same: a cleartext address off
    // the local network is refused, and no request is made.
    let name = ProviderName::new("Shared").unwrap();
    let mut cfg = Config::default();
    cfg.providers.insert(
        name.clone(),
        ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            allow_insecure_http: Some(true),
            ..Default::default()
        },
    );
    let mut harness = Harness::over(cfg, ProviderForm::new_provider);
    if let FormSubject::New(draft) = &mut harness.form.model.mode {
        draft.name = Some(name);
        draft.base_url = Some("http://models.invalid/v1".to_string());
        draft.key = Some(TYPED.to_string().into());
    }
    let row = harness.tested().await;
    assert!(row.detail.contains("cleartext"), "{}", row.detail);
}
