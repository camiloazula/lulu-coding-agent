//! The first turn after a load goes out after the load's reading of the
//! engine, not before it. An engine left to detection (vLLM, Splash) is found,
//! and its window and effort levels read, by a background task started at
//! load; a request built before that task ends carries no thinking fields. The
//! tests start the real agent against the loopback server of
//! `limits_reread.rs` (whose model list is the engine's fixture, and can be
//! slow or never answer), send a chat at once, and read the first body the
//! server saw.

use model::{BackendProtocol, ProviderName};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::limits_reread::FakeOllama;
use super::*;

/// The model vLLM's fixture lists.
const VLLM_MODEL: &str = "RedHatAI/Qwen3.8-27B-INT4";
/// A model Splash's fixture lists, with its levels `low`, `high` and `xhigh`.
const SPLASH_MODEL: &str = "qwen";

/// A config with `provider` speaking `protocol` at `base_url`, its model
/// selected, and nothing else said about the engine: detection finds it.
fn config_for(
    provider: &str,
    protocol: BackendProtocol,
    base_url: &str,
    model: &str,
) -> config::Config {
    let provider = ProviderName::new(provider).unwrap();
    let mut cfg = config::Config {
        model: Some(ModelRef::new(provider.clone(), model)),
        ..config::Config::default()
    };
    cfg.providers.insert(
        provider,
        config::schema::ProviderConfig {
            protocol: Some(protocol),
            base_url: Some(base_url.to_string()),
            ..Default::default()
        },
    );
    cfg
}

fn agent_for(cfg: config::Config, wait: Option<Duration>) -> Agent {
    let agent = Agent::new(
        build_bundle(build_main_agent_options(cfg.model.clone(), cfg, None)).expect("a bundle"),
    );
    match wait {
        Some(wait) => agent.with_first_reading_wait(wait),
        None => agent,
    }
}

/// One chat sent at once, until its turn is idle.
async fn first_chat(
    op_tx: &mpsc::Sender<AgentOp>,
    event_rx: &mut mpsc::Receiver<AgentEvent>,
) -> Duration {
    let started = Instant::now();
    op_tx
        .send(AgentOp::Chat {
            session_id: String::new(),
            text: "hello".to_string(),
            images: Vec::new(),
        })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !matches!(event_rx.recv().await, Some(AgentEvent::TurnIdle) | None) {}
    })
    .await
    .expect("the turn ends");
    started.elapsed()
}

async fn stop(op_tx: mpsc::Sender<AgentOp>, task: AgentTask) {
    op_tx.send(AgentOp::Shutdown).await.ok();
    task.await.unwrap();
}

/// vLLM over Chat Completions with a slow model list: the first request
/// waits for the engine to be found, so it carries the cap vLLM takes.
#[tokio::test]
async fn the_first_request_to_vllm_carries_its_thinking_fields() {
    let fake = FakeOllama::start_engine("vllm").await;
    fake.list_delay_ms.store(150, Ordering::SeqCst);
    let cfg = config_for("vllm", BackendProtocol::OpenAi, &fake.base_url, VLLM_MODEL);
    let (op_tx, mut event_rx, task) = agent_for(cfg, None).start();
    first_chat(&op_tx, &mut event_rx).await;

    let bodies = fake.bodies();
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    assert!(
        bodies[0]["thinking_token_budget"].as_u64().unwrap_or(0) > 0,
        "the first request carries the cap: {}",
        bodies[0]
    );
    stop(op_tx, task).await;
}

/// Splash over Messages: the effort levels its model list names are kept by
/// the reading after detection, so the first request carries the thinking
/// field Splash needs (an omitted one is off there) and the level.
#[tokio::test]
async fn the_first_request_to_splash_over_messages_carries_thinking_and_effort() {
    let fake = FakeOllama::start_engine("splash").await;
    fake.list_delay_ms.store(150, Ordering::SeqCst);
    let root = fake.base_url.trim_end_matches("/v1");
    let cfg = config_for("splash", BackendProtocol::Anthropic, root, SPLASH_MODEL);
    let (op_tx, mut event_rx, task) = agent_for(cfg, None).start();
    first_chat(&op_tx, &mut event_rx).await;

    let bodies = fake.bodies();
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    assert!(bodies[0].get("thinking").is_some(), "{}", bodies[0]);
    assert!(
        bodies[0]["output_config"]["effort"].is_string(),
        "{}",
        bodies[0]
    );
    stop(op_tx, task).await;
}

/// A server whose model list never answers holds the first turn back by the
/// bound and no longer: the request goes out as it did before (no thinking
/// fields), well before the reading's own timeouts end, and the turn ends.
#[tokio::test]
async fn a_reading_that_hangs_holds_the_first_turn_only_for_the_bound() {
    let fake = FakeOllama::start_engine("vllm").await;
    fake.list_hangs.store(true, Ordering::SeqCst);
    let cfg = config_for("vllm", BackendProtocol::OpenAi, &fake.base_url, VLLM_MODEL);
    let bound = Duration::from_millis(200);
    let (op_tx, mut event_rx, task) = agent_for(cfg, Some(bound)).start();
    let took = first_chat(&op_tx, &mut event_rx).await;

    assert!(took >= bound, "it waited for the bound: {took:?}");
    assert!(
        took < Duration::from_millis(1_500),
        "and not for the reading's own timeouts: {took:?}"
    );
    let bodies = fake.bodies();
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    let body: &Value = &bodies[0];
    assert!(body.get("thinking_token_budget").is_none(), "{body}");
    assert!(body.get("reasoning_effort").is_none(), "{body}");
    stop(op_tx, task).await;
}
