//! The limits read again after a turn, against a
//! loopback Ollama that loads its model on the first chat: `/api/ps` lists
//! nothing at load and the model with its `num_ctx` after. One test starts
//! it down, as a server started after lulu is. It records the
//! `reasoning_effort` of every chat request too (`rename_effort.rs` reuses it).

use capabilities_core::RecoverPoisonedLock;
use model::ProviderName;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;

const MODEL: &str = "openai:qwen3-coder:30b";
/// The `num_ctx` the fake's `/api/ps` names once the model is loaded.
const LOADED_WINDOW: usize = 32_768;
/// How long a gauge refresh may take to come.
const LONG: Duration = Duration::from_secs(5);
/// A gap with no request that ends the load's reading: longer than the
/// longest retry backoff (1.5 s), so a reading still retrying is not taken
/// for one that ended.
const QUIET: Duration = Duration::from_secs(2);

/// A loopback Ollama (or, by [`FakeOllama::start_engine`], another engine's
/// model list): its model list, `/api/ps` (empty until a chat loaded
/// the model), and a streamed chat answer reporting `prompt_tokens`. While
/// not `up` it closes every connection unanswered, as a server not started
/// yet gives nothing to read.
pub(super) struct FakeOllama {
    pub(super) base_url: String,
    up: Arc<AtomicBool>,
    requests: Arc<AtomicU32>,
    ps_reads: Arc<AtomicU32>,
    prompt_tokens: Arc<AtomicU32>,
    /// Chat requests fail (500) after loading the model.
    chat_fails: Arc<AtomicBool>,
    /// Chat requests never load the model: `/api/ps` stays empty.
    never_loads: Arc<AtomicBool>,
    /// The `reasoning_effort` of each `POST /v1/chat/completions` the server
    /// saw, in order (`None` when the request carried none).
    chats: Arc<Mutex<Vec<Option<String>>>>,
    /// How long the model list takes to answer, in milliseconds.
    pub(super) list_delay_ms: Arc<AtomicU64>,
    /// The model list never answers (the connection stays open).
    pub(super) list_hangs: Arc<AtomicBool>,
    /// The whole body of each `POST /v1/chat/completions` and
    /// `POST /v1/messages` the server saw, in order.
    bodies: Arc<Mutex<Vec<serde_json::Value>>>,
}

impl FakeOllama {
    pub(super) async fn start() -> Self {
        Self::start_up(true).await
    }

    /// A server whose model list is the fixture `engine` holds under
    /// `sdk/providers/tests/fixtures/engines/` (`vllm`, `splash`).
    pub(super) async fn start_engine(engine: &'static str) -> Self {
        Self::start_with(true, engine).await
    }

    async fn start_up(up: bool) -> Self {
        Self::start_with(up, "ollama").await
    }

    async fn start_with(up: bool, engine: &'static str) -> Self {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind the fake Ollama");
        let base_url = format!("http://{}/v1", listener.local_addr().expect("its address"));
        let ps_reads = Arc::new(AtomicU32::new(0));
        let prompt_tokens = Arc::new(AtomicU32::new(0));
        let loaded = Arc::new(AtomicBool::new(false));
        let up = Arc::new(AtomicBool::new(up));
        let requests = Arc::new(AtomicU32::new(0));
        let (reads, tokens) = (ps_reads.clone(), prompt_tokens.clone());
        let (is_up, count) = (up.clone(), requests.clone());
        let chat_fails = Arc::new(AtomicBool::new(false));
        let fails = chat_fails.clone();
        let never_loads = Arc::new(AtomicBool::new(false));
        let stays_empty = never_loads.clone();
        let chats = Arc::new(Mutex::new(Vec::new()));
        let record = chats.clone();
        let list_delay_ms = Arc::new(AtomicU64::new(0));
        let list_hangs = Arc::new(AtomicBool::new(false));
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let (delay, hangs, whole) = (list_delay_ms.clone(), list_hangs.clone(), bodies.clone());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let (reads, tokens, loaded) = (reads.clone(), tokens.clone(), loaded.clone());
                let (is_up, count) = (is_up.clone(), count.clone());
                let fails = fails.clone();
                let stays_empty = stays_empty.clone();
                let record = record.clone();
                let (delay, hangs, whole) = (delay.clone(), hangs.clone(), whole.clone());
                tokio::spawn(async move {
                    let (head, body) = read_request(&mut socket).await;
                    let mut line = head.split_whitespace();
                    let method = line.next().unwrap_or("");
                    let path = line.next().unwrap_or("/");
                    let path = path.split('?').next().unwrap_or("/");
                    count.fetch_add(1, Ordering::SeqCst);
                    if !is_up.load(Ordering::SeqCst) {
                        return;
                    }
                    let (status, kind, body) = match (method, path) {
                        ("GET", "/v1/models") => {
                            if hangs.load(Ordering::SeqCst) {
                                return std::future::pending().await;
                            }
                            let wait = delay.load(Ordering::SeqCst);
                            if wait > 0 {
                                tokio::time::sleep(Duration::from_millis(wait)).await;
                            }
                            (200, "application/json", fixture(engine, "models.json"))
                        }
                        ("GET", "/api/ps") => {
                            reads.fetch_add(1, Ordering::SeqCst);
                            let ps = if loaded.load(Ordering::SeqCst) {
                                fixture(engine, "api-ps.json")
                            } else {
                                json!({"models": []}).to_string()
                            };
                            (200, "application/json", ps)
                        }
                        ("POST", "/v1/chat/completions") => {
                            let request: serde_json::Value =
                                serde_json::from_str(&body).unwrap_or_default();
                            whole.lock().recover_poisoned().push(request.clone());
                            record
                                .lock()
                                .recover_poisoned()
                                .push(request["reasoning_effort"].as_str().map(str::to_string));
                            loaded.store(!stays_empty.load(Ordering::SeqCst), Ordering::SeqCst);
                            if fails.load(Ordering::SeqCst) {
                                return answer(&mut socket, 500, "application/json", "{}").await;
                            }
                            let usage = json!({
                                "prompt_tokens": tokens.load(Ordering::SeqCst),
                                "completion_tokens": 1,
                            });
                            let chunk = |delta: serde_json::Value, finish: serde_json::Value| {
                                json!({
                                    "id": "c",
                                    "object": "chat.completion.chunk",
                                    "choices": [{"index": 0, "delta": delta, "finish_reason": finish}],
                                })
                            };
                            let mut end = chunk(json!({}), json!("stop"));
                            end["usage"] = usage;
                            let body = format!(
                                "data: {}\n\ndata: {end}\n\ndata: [DONE]\n\n",
                                chunk(json!({"content": "ok"}), serde_json::Value::Null)
                            );
                            (200, "text/event-stream", body)
                        }
                        ("POST", "/v1/messages") => {
                            let request: serde_json::Value =
                                serde_json::from_str(&body).unwrap_or_default();
                            whole.lock().recover_poisoned().push(request);
                            (200, "text/event-stream", MESSAGES_ANSWER.to_string())
                        }
                        _ => (404, "application/json", String::new()),
                    };
                    answer(&mut socket, status, kind, &body).await;
                });
            }
        });
        Self {
            base_url,
            up,
            requests,
            ps_reads,
            prompt_tokens,
            chat_fails,
            never_loads,
            chats,
            list_delay_ms,
            list_hangs,
            bodies,
        }
    }

    /// The whole body of each chat request (either protocol) the server saw,
    /// in order.
    pub(super) fn bodies(&self) -> Vec<serde_json::Value> {
        self.bodies.lock().recover_poisoned().clone()
    }

    /// The `reasoning_effort` of each chat request the server saw, in order.
    pub(super) fn efforts(&self) -> Vec<Option<String>> {
        self.chats.lock().recover_poisoned().clone()
    }

    /// Wait until no request has come for a while, after at least one: the
    /// load's reading is over.
    async fn quiet(&self) {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let seen = self.requests.load(Ordering::SeqCst);
                tokio::time::sleep(QUIET).await;
                if seen > 0 && self.requests.load(Ordering::SeqCst) == seen {
                    break;
                }
            }
        })
        .await
        .expect("the load's reading ends");
    }

    fn ps_reads(&self) -> u32 {
        self.ps_reads.load(Ordering::SeqCst)
    }

    /// Send turns until `/api/ps` was read `count` times. A turn that ends
    /// while a reading still runs (the load's or the turn before's) starts
    /// none and spends none of the three, and from outside nothing says when
    /// a reading is over: the next turn is the wait. Not a number of turns,
    /// which a slow reading outlasts: a limit of 30 s, which a reading that
    /// never starts runs into.
    async fn turns_until_ps_read(
        &self,
        count: u32,
        op_tx: &mpsc::Sender<AgentOp>,
        event_rx: &mut mpsc::Receiver<AgentEvent>,
    ) {
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                chat(op_tx, event_rx).await;
                if self.ps_reads() >= count {
                    break;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("/api/ps read {} times, not {count}", self.ps_reads()));
    }

    /// Wait until `/api/ps` was read `count` times.
    async fn ps_read(&self, count: u32) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while self.ps_reads() < count {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("/api/ps read {} times, not {count}", self.ps_reads()));
    }
}

/// Read one HTTP request: its head (request line and headers) and its whole
/// body, as far as `content-length` says (a short read ends with what came).
async fn read_request(socket: &mut tokio::net::TcpStream) -> (String, String) {
    let mut raw = Vec::new();
    let mut buf = vec![0_u8; 64 * 1024];
    loop {
        let n = socket.read(&mut buf).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
        let Some(end) = raw.windows(4).position(|window| window == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&raw[..end]).to_string();
        let length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0);
        if raw.len() >= end + 4 + length {
            let body = String::from_utf8_lossy(&raw[end + 4..end + 4 + length]).to_string();
            return (head, body);
        }
    }
    (String::from_utf8_lossy(&raw).to_string(), String::new())
}

/// Write one HTTP response and close.
async fn answer(socket: &mut tokio::net::TcpStream, status: u16, kind: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = socket.write_all(response.as_bytes()).await;
}

/// A streamed Messages answer: one word, then the end of the turn.
const MESSAGES_ANSWER: &str = concat!(
    "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":1}}}\n\n",
    "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"ok\"}}\n\n",
    "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":1}}\n\n",
    "data: {\"type\":\"message_stop\"}\n\n",
);

fn fixture(engine: &str, name: &str) -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../providers/tests/fixtures/engines")
            .join(engine)
            .join(name),
    )
    .unwrap_or_else(|error| panic!("{name}: {error}"))
}

/// An agent on `fake`'s model, its window configured when `configured`.
fn agent_on(fake: &FakeOllama, configured: Option<usize>) -> Agent {
    let model: ModelRef = MODEL.parse().unwrap();
    let mut cfg = config::Config::default();
    let provider = cfg.providers.entry(ProviderName::openai()).or_default();
    provider.base_url = Some(fake.base_url.clone());
    cfg.set_model_settings(
        &model,
        model::ModelSettings {
            context_window: configured,
            ..model::ModelSettings::default()
        },
    );
    Agent::new(build_bundle(build_main_agent_options(Some(model), cfg, None)).expect("bundle"))
}

/// One `Chat` and the gauge's windows until its `TurnIdle`.
async fn chat(
    op_tx: &mpsc::Sender<AgentOp>,
    event_rx: &mut mpsc::Receiver<AgentEvent>,
) -> Vec<usize> {
    op_tx
        .send(AgentOp::Chat {
            session_id: String::new(),
            text: "hello".to_string(),
            images: Vec::new(),
        })
        .await
        .unwrap();
    let mut windows = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match event_rx.recv().await.expect("the agent runs") {
                AgentEvent::ContextUsage { window_tokens, .. } => windows.push(window_tokens),
                AgentEvent::TurnIdle => break,
                _ => {}
            }
        }
    })
    .await
    .expect("the turn ends");
    windows
}

/// The next gauge refresh's window, if one comes within `wait`.
async fn next_window(event_rx: &mut mpsc::Receiver<AgentEvent>, wait: Duration) -> Option<usize> {
    tokio::time::timeout(wait, async {
        loop {
            if let AgentEvent::ContextUsage { window_tokens, .. } = event_rx.recv().await? {
                return Some(window_tokens);
            }
        }
    })
    .await
    .ok()
    .flatten()
}

/// Nothing at load, the engine's window after the first turn: it is read
/// again then, the gauge shows it, and a window read from the engine is not
/// read again after the next turn.
#[tokio::test]
async fn a_window_the_engine_names_only_once_loaded_is_learned_after_the_first_turn() {
    let fake = FakeOllama::start().await;
    let (op_tx, mut event_rx, agent_task) = agent_on(&fake, None).start();
    fake.ps_read(1).await;
    // The load's gauge, then the report that the engine was detected.
    for _ in 0..2 {
        assert_eq!(next_window(&mut event_rx, LONG).await, Some(0));
    }

    let during = chat(&op_tx, &mut event_rx).await;
    assert!(during.iter().all(|window| *window == 0), "{during:?}");
    assert_eq!(next_window(&mut event_rx, LONG).await, Some(LOADED_WINDOW));
    assert_eq!(fake.ps_reads(), 2, "read once at load, once after the turn");

    let after = chat(&op_tx, &mut event_rx).await;
    assert!(
        after.iter().all(|window| *window == LOADED_WINDOW),
        "{after:?}"
    );
    // One more turn: a reading wrongly spawned after the last one would
    // have reached the server by the end of this one.
    chat(&op_tx, &mut event_rx).await;
    assert_eq!(fake.ps_reads(), 2, "the engine's window is not read again");

    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}

/// An engine detected that names no window yet (Ollama before its model is
/// loaded) is still reported: a frontend offers settings by the engine (a
/// `thinking` switch), so it is told when detection finishes, not at the
/// next turn. The report is a second gauge refresh after the first one the
/// load publishes.
#[tokio::test]
async fn a_detected_engine_is_reported_even_with_no_window() {
    let fake = FakeOllama::start().await;
    fake.never_loads.store(true, Ordering::SeqCst);
    let (op_tx, mut event_rx, agent_task) = agent_on(&fake, None).start();
    assert_eq!(
        next_window(&mut event_rx, LONG).await,
        Some(0),
        "the load's"
    );
    fake.ps_read(1).await;
    assert_eq!(
        next_window(&mut event_rx, LONG).await,
        Some(0),
        "the report that the engine was detected"
    );

    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}

/// A response that reports a prompt larger than the engine's window reads
/// the limits again: the server serves more than lulu thought.
#[tokio::test]
async fn a_prompt_beyond_the_window_reads_the_limits_again() {
    let fake = FakeOllama::start().await;
    let (op_tx, mut event_rx, agent_task) = agent_on(&fake, None).start();
    fake.ps_read(1).await;
    // The load's gauge, then the report that the engine was detected.
    for _ in 0..2 {
        assert_eq!(next_window(&mut event_rx, LONG).await, Some(0));
    }
    chat(&op_tx, &mut event_rx).await;
    assert_eq!(next_window(&mut event_rx, LONG).await, Some(LOADED_WINDOW));

    fake.prompt_tokens
        .store(u32::try_from(LOADED_WINDOW * 2).unwrap(), Ordering::SeqCst);
    chat(&op_tx, &mut event_rx).await;
    fake.ps_read(3).await;

    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}

/// A configured window is never replaced, nor read again after a turn.
#[tokio::test]
async fn a_configured_window_is_never_read_again() {
    let fake = FakeOllama::start().await;
    let (op_tx, mut event_rx, agent_task) = agent_on(&fake, Some(16_384)).start();
    fake.ps_read(1).await;

    let windows = chat(&op_tx, &mut event_rx).await;
    assert!(
        windows.iter().all(|window| *window == 16_384),
        "{windows:?}"
    );
    chat(&op_tx, &mut event_rx).await;
    assert_eq!(fake.ps_reads(), 1, "only the load's reading");

    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}

/// A server that was not up at load (started after lulu) is detected after
/// the first turn, and its window learned then. The load's reading is over
/// before the server comes up, so only the reading after the turn can find
/// it.
#[tokio::test]
async fn an_engine_down_at_load_is_found_after_the_first_turn() {
    let fake = FakeOllama::start_up(false).await;
    let (op_tx, mut event_rx, agent_task) = agent_on(&fake, None).start();
    fake.quiet().await;
    assert_eq!(fake.ps_reads(), 0, "nothing detected at load");

    fake.up.store(true, Ordering::SeqCst);
    chat(&op_tx, &mut event_rx).await;
    assert_eq!(next_window(&mut event_rx, LONG).await, Some(LOADED_WINDOW));
    assert_eq!(fake.ps_reads(), 1, "read once, after the turn");

    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}

/// A turn that failed after its request reached the server may still have
/// loaded the model: the limits are read again after it too.
#[tokio::test]
async fn a_failed_turn_reads_the_limits_again() {
    let fake = FakeOllama::start().await;
    fake.chat_fails.store(true, Ordering::SeqCst);
    let (op_tx, mut event_rx, agent_task) = agent_on(&fake, None).start();
    fake.ps_read(1).await;

    op_tx
        .send(AgentOp::Chat {
            session_id: String::new(),
            text: "hello".to_string(),
            images: Vec::new(),
        })
        .await
        .unwrap();
    // The failed turn's own refresh comes first, with no window yet.
    // The failed chat is retried (0.5 s, then 1 s) before the turn fails.
    let learned = tokio::time::timeout(Duration::from_secs(10), async {
        while next_window(&mut event_rx, LONG).await != Some(LOADED_WINDOW) {}
    })
    .await;
    assert!(
        learned.is_ok(),
        "the gauge shows the window learned after the failed turn"
    );

    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}

/// An engine that never names a window is read again after three turns at
/// most, then left alone; a model switch
/// reads it again.
#[tokio::test]
async fn an_unknown_window_is_read_again_three_times_then_left() {
    let fake = FakeOllama::start().await;
    fake.never_loads.store(true, Ordering::SeqCst);
    let (op_tx, mut event_rx, agent_task) = agent_on(&fake, None).start();
    fake.ps_read(1).await;

    fake.turns_until_ps_read(1 + 3, &op_tx, &mut event_rx).await;
    // Then no more, however many turns follow: the third is spent when its
    // reading starts, so no fourth can be under way.
    for _ in 0..3 {
        chat(&op_tx, &mut event_rx).await;
    }
    assert_eq!(fake.ps_reads(), 1 + 3, "the load's, then three after turns");

    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::SetModel {
            session_id: String::new(),
            model: "openai:nemotron-3.5-lightning:30b-a3b-q4_K_M"
                .parse()
                .unwrap(),
            cfg: None,
            reply: reply_tx,
        })
        .await
        .unwrap();
    reply_rx.await.unwrap().expect("the switch succeeds");
    fake.ps_read(5).await;
    fake.turns_until_ps_read(6, &op_tx, &mut event_rx).await;

    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}

/// A turn that failed before the server answered proves nothing about the
/// window: its reading does not count toward the three, so a server that
/// comes up later is still read.
#[tokio::test]
async fn failed_turns_do_not_spend_the_reads() {
    let fake = FakeOllama::start().await;
    fake.never_loads.store(true, Ordering::SeqCst);
    fake.chat_fails.store(true, Ordering::SeqCst);
    let (op_tx, mut event_rx, agent_task) = agent_on(&fake, None).start();
    fake.ps_read(1).await;

    for read in 0..5 {
        fake.turns_until_ps_read(2 + read, &op_tx, &mut event_rx)
            .await;
    }

    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}
