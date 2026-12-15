//! The retry after a reply that was only reasoning, end to end through a real
//! provider (#204): every request the retry builds carries the engine's own
//! off switch where the engine's profile records one (oMLX; the documented
//! local engines write theirs in `providers`' own tests), and today's request
//! elsewhere.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::sync::atomic::{AtomicUsize, Ordering};

use model::{BackendProtocol, Engine, EngineChoice};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

use super::*;

/// A Chat Completions reply that is only reasoning, cut off at the length
/// limit.
const REASONING_ONLY: &str = concat!(
    "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"hmm\"},\"finish_reason\":null}]}\n\n",
    "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\n\n",
    "data: [DONE]\n\n",
);

/// A Chat Completions answer.
pub(super) const ANSWER: &str = concat!(
    "data: {\"choices\":[{\"delta\":{\"content\":\"alpha-marker\"},\"finish_reason\":null}]}\n\n",
    "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
    "data: [DONE]\n\n",
);

/// A Chat Completions reply whose stream ends inside a tool call.
const BROKEN_TOOL_CALL: &str = concat!(
    "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"type\":\"function\",",
    "\"function\":{\"name\":\"read\",\"arguments\":\"{\\\"pa\"}}]},\"finish_reason\":null}]}\n\n",
);

/// A Messages reply that is only reasoning, cut off at the length limit.
const MESSAGES_REASONING_ONLY: &str = concat!(
    "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":1}}}\n\n",
    "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"hmm\"}}\n\n",
    "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"max_tokens\"},\"usage\":{\"output_tokens\":1}}\n\n",
    "data: {\"type\":\"message_stop\"}\n\n",
);

/// A Messages answer.
pub(super) const MESSAGES_ANSWER: &str = concat!(
    "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":1}}}\n\n",
    "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"alpha-marker\"}}\n\n",
    "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":1}}\n\n",
    "data: {\"type\":\"message_stop\"}\n\n",
);

/// A loopback server answering its requests in order from `replies` (the
/// last again for any after them); every request body is sent on the channel.
pub(super) async fn serve(replies: Vec<&'static str>) -> (String, mpsc::UnboundedReceiver<Value>) {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind");
    let root = format!("http://{}", listener.local_addr().expect("address"));
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut served = 0_usize;
        while let Ok((mut socket, _)) = listener.accept().await {
            let reply = replies[served.min(replies.len() - 1)];
            served += 1;
            let mut raw = Vec::new();
            let mut buf = [0_u8; 8192];
            let body = loop {
                let Ok(n) = socket.read(&mut buf).await else {
                    break None;
                };
                if n == 0 {
                    break None;
                }
                raw.extend_from_slice(&buf[..n]);
                let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
                    continue;
                };
                let head = String::from_utf8_lossy(&raw[..end]).to_ascii_lowercase();
                let length = head
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:")?.trim().parse().ok())
                    .unwrap_or(0_usize);
                if raw.len() >= end + 4 + length {
                    break Some(raw[end + 4..end + 4 + length].to_vec());
                }
            };
            if let Some(body) = body {
                let _ = tx.send(serde_json::from_slice(&body).unwrap_or(Value::Null));
            }
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    (root, rx)
}

/// An endpoint no other test shares: the engine a test names is remembered
/// per endpoint for the whole process, and a port is reused once its server
/// is gone. The server ignores the path.
pub(super) fn unique(root: &str) -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!("{root}/off-switch-{}", NEXT.fetch_add(1, Ordering::SeqCst))
}

/// The levels the person declared for the provider in these tests: lulu sends
/// an effort only for levels it can back (#356).
fn declared() -> Vec<String> {
    ["low", "high"].map(String::from).to_vec()
}

/// Run one turn at effort `high` against a server on `engine` answering
/// `replies`, over `protocol`, and the request bodies it saw.
async fn retry_bodies(
    protocol: BackendProtocol,
    engine: Option<Engine>,
    replies: Vec<&'static str>,
) -> Vec<Value> {
    retry_bodies_with(
        protocol,
        engine,
        replies,
        model::ModelSettings::default(),
        "go",
    )
    .await
}

/// [`retry_bodies`] for a model with `settings` (a configured reasoning
/// budget, say).
async fn retry_bodies_with(
    protocol: BackendProtocol,
    engine: Option<Engine>,
    replies: Vec<&'static str>,
    settings: model::ModelSettings,
    prompt: &str,
) -> Vec<Value> {
    let (root, mut seen) = serve(replies).await;
    let base_url = unique(&root);
    if let Some(engine) = engine {
        providers::ensure_detected(
            protocol,
            &base_url,
            None,
            EngineChoice::Named(engine),
            false,
        )
        .await;
    }
    let model: Arc<dyn Model> = match protocol {
        BackendProtocol::OpenAi => Arc::new(
            providers::OpenAIProvider::with_base_url(base_url, "k")
                .model("m")
                .with_declared_effort_levels(declared())
                .with_settings(settings),
        ),
        BackendProtocol::Anthropic => Arc::new(
            providers::AnthropicProvider::with_base_url(base_url, "k")
                .model("m")
                .with_declared_effort_levels(declared())
                .with_settings(settings),
        ),
    };
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(model)
            .system_prompt("sys")
            .effort(LiveSetting::new("effort", vec!["low", "high"], "high"))
            .build()
            .expect("test agent has a model"),
    );
    let result = agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt(prompt))
        .await
        .expect("the run ends");
    assert_eq!(result.end, RunEnd::Output("alpha-marker".into()));
    let mut bodies = Vec::new();
    while let Ok(body) = seen.try_recv() {
        bodies.push(body);
    }
    bodies
}

/// Whether `body` (Chat Completions) ends on the answer-now nudge the retry
/// is asked with.
fn ends_on_the_answer_nudge(body: &Value) -> bool {
    body["messages"]
        .as_array()
        .and_then(|messages| messages.last())
        .is_some_and(|message| {
            message["content"]
                == notice(
                    crate::NudgeKind::LengthAnswer,
                    finish::MAX_TOKENS_ANSWER_NUDGE,
                )
                .as_str()
        })
}

/// On oMLX the retry carries its off switch, and no effort hint; the request
/// before it carried the effort as always.
#[tokio::test]
async fn the_retry_carries_omlxs_off_switch() {
    let bodies = retry_bodies(
        BackendProtocol::OpenAi,
        Some(Engine::Omlx),
        vec![REASONING_ONLY, ANSWER],
    )
    .await;
    assert_eq!(bodies.len(), 2, "{bodies:?}");
    // oMLX's cap is measured on Messages only, so Chat Completions carries
    // the allowance in `max_tokens` alone (the answer's 8,192 and 2,048 more)
    // and no effort hint; the retry asks for the answer's room.
    assert!(bodies[0].get("reasoning_effort").is_none(), "{}", bodies[0]);
    assert!(bodies[0].get("chat_template_kwargs").is_none());
    assert_eq!(bodies[0]["max_tokens"], 10_240);
    assert_eq!(bodies[1]["max_tokens"], 8_192);
    assert!(ends_on_the_answer_nudge(&bodies[1]), "{}", bodies[1]);
    assert_eq!(
        bodies[1]["chat_template_kwargs"],
        json!({"enable_thinking": false})
    );
    assert!(bodies[1].get("reasoning_effort").is_none(), "{}", bodies[1]);
}

/// The same over the Messages protocol: `thinking: {type: disabled}`.
#[tokio::test]
async fn the_retry_carries_omlxs_off_switch_over_messages() {
    let bodies = retry_bodies(
        BackendProtocol::Anthropic,
        Some(Engine::Omlx),
        vec![MESSAGES_REASONING_ONLY, MESSAGES_ANSWER],
    )
    .await;
    assert_eq!(bodies.len(), 2, "{bodies:?}");
    // The first request carries the thinking allowance through oMLX's cap
    // (`budget_tokens`, 2,048) and asks for the answer's room plus it.
    assert_eq!(
        bodies[0]["thinking"],
        json!({"type": "enabled", "budget_tokens": 2_048})
    );
    assert!(bodies[0].get("output_config").is_none(), "{}", bodies[0]);
    assert_eq!(bodies[0]["max_tokens"], 10_240);
    assert_eq!(bodies[1]["thinking"], json!({"type": "disabled"}));
    assert_eq!(bodies[1]["max_tokens"], 8_192);
    assert!(bodies[1].get("output_config").is_none(), "{}", bodies[1]);
}

/// A retry sent again (its stream broke inside a tool call) is still a
/// request without reasoning: the off switch is on the re-send too.
#[tokio::test]
async fn a_resent_retry_keeps_the_off_switch() {
    let bodies = retry_bodies(
        BackendProtocol::OpenAi,
        Some(Engine::Omlx),
        vec![REASONING_ONLY, BROKEN_TOOL_CALL, ANSWER],
    )
    .await;
    assert_eq!(bodies.len(), 3, "{bodies:?}");
    for retry in &bodies[1..] {
        assert_eq!(
            retry["chat_template_kwargs"],
            json!({"enable_thinking": false}),
            "{retry}"
        );
        assert!(retry.get("reasoning_effort").is_none(), "{retry}");
    }
}

/// An engine with no recorded off switch gets today's retry: no effort hint
/// and nothing else. (An engine whose adapter lands later
/// changes its own row, not this one: `None` is a server lulu does not know.)
#[tokio::test]
async fn an_engine_with_no_off_switch_gets_todays_retry() {
    let bodies = retry_bodies(BackendProtocol::OpenAi, None, vec![REASONING_ONLY, ANSWER]).await;
    assert_eq!(bodies.len(), 2);
    assert!(bodies[1].get("reasoning_effort").is_none());
    assert!(bodies[1].get("chat_template_kwargs").is_none());
}

/// A configured `reasoning_budget` is the allowance: oMLX's cap carries it
/// and `max_tokens` is the answer's room plus it. Without an engine that has
/// a cap, today's effort hint is sent and `max_tokens` still holds the room.
#[tokio::test]
async fn a_configured_reasoning_budget_reaches_the_engines_cap_and_max_tokens() {
    let settings = model::ModelSettings {
        reasoning_budget: Some(1_500),
        ..model::ModelSettings::default()
    };
    let bodies = retry_bodies_with(
        BackendProtocol::Anthropic,
        Some(Engine::Omlx),
        vec![MESSAGES_REASONING_ONLY, MESSAGES_ANSWER],
        settings.clone(),
        "go",
    )
    .await;
    assert_eq!(
        bodies[0]["thinking"],
        json!({"type": "enabled", "budget_tokens": 1_500})
    );
    assert_eq!(bodies[0]["max_tokens"], 8_192 + 1_500);
    let bodies = retry_bodies_with(
        BackendProtocol::Anthropic,
        None,
        vec![MESSAGES_REASONING_ONLY, MESSAGES_ANSWER],
        settings.clone(),
        "go",
    )
    .await;
    assert_eq!(bodies[0]["output_config"]["effort"], "high");
    assert!(bodies[0].get("thinking").is_none(), "{}", bodies[0]);
    assert_eq!(bodies[0]["max_tokens"], 8_192 + 1_500);

    // The engine that takes the budget as its cap is not cut a second time at
    // the budget: a reply that thought past it (1,875 tokens against 1,500),
    // inside the run's count of half as long again, is read whole, in one
    // request.
    let past_the_cap = messages_thinking_then_answer(7_500);
    let bodies = retry_bodies_with(
        BackendProtocol::Anthropic,
        Some(Engine::Omlx),
        vec![past_the_cap, MESSAGES_ANSWER],
        settings,
        "go",
    )
    .await;
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    assert_eq!(
        bodies[0]["thinking"],
        json!({"type": "enabled", "budget_tokens": 1_500})
    );
}

/// `bytes` of thinking that repeats nothing, as the text of a JSON string.
fn varied_words(bytes: usize) -> String {
    use std::fmt::Write as _;
    let mut thought = String::new();
    let mut line = 0_u32;
    while thought.len() < bytes {
        let _ = write!(
            thought,
            "case {line} weighs the options: {:x}\\n",
            line.wrapping_mul(2_654_435_761)
        );
        line += 1;
    }
    thought
}

/// A Messages reply that thinks `bytes` and then answers.
fn messages_thinking_then_answer(bytes: usize) -> &'static str {
    Box::leak(
        format!(
            concat!(
                "data: {{\"type\":\"message_start\",\"message\":{{\"usage\":{{\"input_tokens\":1}}}}}}\n\n",
                "data: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"thinking_delta\",\"thinking\":\"{}\"}}}}\n\n",
                "data: {{\"type\":\"content_block_delta\",\"index\":1,\"delta\":{{\"type\":\"text_delta\",\"text\":\"alpha-marker\"}}}}\n\n",
                "data: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"end_turn\"}},\"usage\":{{\"output_tokens\":1}}}}\n\n",
                "data: {{\"type\":\"message_stop\"}}\n\n",
            ),
            varied_words(bytes)
        )
        .into_boxed_str(),
    )
}

/// A Chat Completions reply that reasons for `bytes` and then answers.
fn chat_reasoning_then_answer(bytes: usize) -> &'static str {
    Box::leak(
        format!(
            concat!(
                "data: {{\"choices\":[{{\"delta\":{{\"reasoning_content\":\"{}\"}},\"finish_reason\":null}}]}}\n\n",
                "data: {{\"choices\":[{{\"delta\":{{\"content\":\"alpha-marker\"}},\"finish_reason\":null}}]}}\n\n",
                "data: {{\"choices\":[{{\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\n",
                "data: [DONE]\n\n",
            ),
            varied_words(bytes)
        )
        .into_boxed_str(),
    )
}

/// The incident, through a real provider: Ollama's list published `low` to
/// `xhigh` for the model, so the level goes on the wire and the run does not
/// add a cut at its 2,048-token allowance. A reply that reasoned for 3,000
/// tokens is read whole, in one request, at the level the session holds.
#[tokio::test]
async fn a_level_the_list_published_is_sent_and_the_thinking_is_not_cut() {
    let (root, mut seen) = serve(vec![chat_reasoning_then_answer(12_000)]).await;
    let base_url = unique(&root);
    providers::ensure_detected(
        BackendProtocol::OpenAi,
        &base_url,
        None,
        EngineChoice::Named(Engine::Ollama),
        false,
    )
    .await;
    // What Ollama's `/api/show` answered for the incident's model.
    providers::engine::seed_ollama_show(
        &base_url,
        "m",
        &json!({"thinking": {"values": [false, "low", "medium", "high", "xhigh", "max"]}}),
    );
    let model = providers::OpenAIProvider::with_base_url(base_url, "k").model("m");
    assert!(
        model.engine_profile().thinking.has_off_switch(),
        "the run's own cut would apply: the profile has the switch"
    );
    assert_eq!(
        model.effort_step("xhigh"),
        Some(model::EffortStep {
            sent: "xhigh",
            below: Some("high")
        })
    );
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .effort(LiveSetting::new(
                "effort",
                vec!["low", "medium", "high", "xhigh"],
                "xhigh",
            ))
            .build()
            .expect("test agent has a model"),
    );
    let result = agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("the run ends");
    assert_eq!(result.end, RunEnd::Output("alpha-marker".into()));
    let mut bodies = Vec::new();
    while let Ok(body) = seen.try_recv() {
        bodies.push(body);
    }
    assert_eq!(bodies.len(), 1, "one request, never cut");
    assert_eq!(bodies[0]["reasoning_effort"], "xhigh", "{}", bodies[0]);
    assert_eq!(bodies[0]["max_tokens"], 10_240);
}

/// A configured `max_tokens` is the whole reply: with no `reasoning_budget`
/// the plan leaves no allowance, so nothing is capped (no `budget_tokens: 0`)
/// and, oMLX ignoring the effort hint, no level goes out either (#356); with a
/// budget the allowance comes on top of it.
#[tokio::test]
async fn a_configured_max_tokens_is_the_whole_reply_unless_a_budget_comes_on_top() {
    let answers = vec![MESSAGES_REASONING_ONLY, MESSAGES_ANSWER];
    let reply_only = model::ModelSettings {
        max_tokens: Some(4_000),
        ..model::ModelSettings::default()
    };
    let bodies = retry_bodies_with(
        BackendProtocol::Anthropic,
        Some(Engine::Omlx),
        answers.clone(),
        reply_only.clone(),
        "go",
    )
    .await;
    assert!(bodies[0].get("thinking").is_none(), "{}", bodies[0]);
    assert!(bodies[0].get("output_config").is_none(), "{}", bodies[0]);
    assert_eq!(bodies[0]["max_tokens"], 4_000);
    let with_budget = model::ModelSettings {
        reasoning_budget: Some(1_000),
        ..reply_only
    };
    let bodies = retry_bodies_with(
        BackendProtocol::Anthropic,
        Some(Engine::Omlx),
        answers,
        with_budget,
        "go",
    )
    .await;
    assert_eq!(
        bodies[0]["thinking"],
        json!({"type": "enabled", "budget_tokens": 1_000})
    );
    assert_eq!(bodies[0]["max_tokens"], 5_000);
}

/// Near the window's end `max_tokens` shrinks, and the cap shrinks with it:
/// `budget_tokens` stays under `max_tokens`, with the answer's room left.
#[tokio::test]
async fn near_the_windows_end_the_cap_stays_under_max_tokens() {
    let settings = model::ModelSettings {
        context_window: Some(4_096),
        reasoning_budget: Some(2_000),
        ..model::ModelSettings::default()
    };
    let long = "word ".repeat(1_830);
    let bodies = retry_bodies_with(
        BackendProtocol::Anthropic,
        Some(Engine::Omlx),
        vec![MESSAGES_ANSWER],
        settings,
        &long,
    )
    .await;
    // Near the threshold the run first asks the engine to count the request
    // (a body with no `max_tokens`); the completion is the one that has it.
    let request = bodies
        .iter()
        .find(|body| body.get("max_tokens").is_some())
        .expect("a completion request");
    let max_tokens = request["max_tokens"].as_u64().expect("max_tokens");
    // A 4,096 window holds back a 1,024 reply and a 1,024 allowance (half the
    // window is 2,048); the long prompt leaves only a little over the reply.
    assert!(max_tokens < 1_300, "{max_tokens}");
    let budget = request["thinking"]["budget_tokens"]
        .as_u64()
        .unwrap_or_else(|| panic!("a cap: {request}"));
    assert!(budget < max_tokens, "{budget} under {max_tokens}");
    assert!(
        max_tokens - budget >= 1_024,
        "the answer keeps its room: {budget} of {max_tokens}"
    );
}

/// #356: an engine whose profile says it ignores the effort hint (`mlx_lm`,
/// measured) is sent no level, whatever the session holds; one that reads it
/// and records no cap (`SGLang`) is sent the level as ever. (One that also
/// takes a cap, vLLM or llama.cpp, is sent the level beside the cap:
/// [`the_level_reaches_an_engine_that_takes_it_beside_the_cap`].)
#[tokio::test]
async fn an_engine_that_ignores_effort_is_sent_no_level() {
    let ignoring = retry_bodies(BackendProtocol::OpenAi, Some(Engine::MlxLm), vec![ANSWER]).await;
    assert_eq!(ignoring.len(), 1, "{ignoring:?}");
    assert!(
        ignoring[0].get("reasoning_effort").is_none(),
        "{}",
        ignoring[0]
    );

    let reading = retry_bodies(BackendProtocol::OpenAi, Some(Engine::Sglang), vec![ANSWER]).await;
    assert_eq!(reading[0]["reasoning_effort"], "high", "{}", reading[0]);
    // The request still thinks: its reply room is what the engine that reads
    // the level gets, so only the level is left out.
    assert_eq!(ignoring[0]["max_tokens"], reading[0]["max_tokens"]);
}

/// vLLM, Splash and llama.cpp honour the effort hint and take a thinking cap
/// (#223, #221; Splash from its source, which reasons at `output_config.effort`
/// once the cap makes `thinking` `enabled`), so while the plan holds an allowance a request carries both: the
/// session's level and the allowance as the engine's budget, on both APIs,
/// except llama.cpp over Messages, which drops the level: the budget alone.
/// oMLX, which ignores the level, still gets the cap alone
/// ([`the_retry_carries_omlxs_off_switch_over_messages`]).
#[tokio::test]
async fn the_level_reaches_an_engine_that_takes_it_beside_the_cap() {
    for (engine, budget) in [
        (Engine::LlamaCpp, "thinking_budget_tokens"),
        (Engine::Vllm, "thinking_token_budget"),
        (Engine::Splash, "thinking_token_budget"),
    ] {
        let chat = retry_bodies(BackendProtocol::OpenAi, Some(engine), vec![ANSWER]).await;
        assert_eq!(chat.len(), 1, "{engine}: {chat:?}");
        assert_eq!(chat[0]["reasoning_effort"], "high", "{engine}: {}", chat[0]);
        assert_eq!(chat[0][budget], 2_048, "{engine}: {}", chat[0]);
        assert_eq!(chat[0]["max_tokens"], 10_240, "{engine}: {}", chat[0]);

        let messages = retry_bodies(
            BackendProtocol::Anthropic,
            Some(engine),
            vec![MESSAGES_ANSWER],
        )
        .await;
        assert_eq!(messages.len(), 1, "{engine}: {messages:?}");
        let level = match engine {
            Engine::LlamaCpp => Value::Null,
            _ => json!({"effort": "high"}),
        };
        assert_eq!(
            messages[0]["output_config"], level,
            "{engine}: {}",
            messages[0]
        );
        assert_eq!(
            messages[0]["thinking"],
            json!({"type": "enabled", "budget_tokens": 2_048}),
            "{engine}: {}",
            messages[0]
        );
    }
}

/// Splash treats an omitted `thinking` over Messages as disabled and reasons
/// at `output_config.effort` only under `enabled` or `adaptive`. With a
/// configured `max_tokens` and no `reasoning_budget` the plan leaves no
/// allowance, so there is no cap to write; a request that thinks (the default)
/// is then `thinking: {type: adaptive}` beside the level, bounded by
/// `max_tokens` as configured, where vLLM sends no `thinking` at all. Chat
/// Completions needs neither: the level alone makes it reason.
#[tokio::test]
async fn splash_thinks_adaptively_over_messages_where_no_cap_can_be_written() {
    let reply_only = model::ModelSettings {
        max_tokens: Some(4_000),
        ..model::ModelSettings::default()
    };
    let messages = retry_bodies_with(
        BackendProtocol::Anthropic,
        Some(Engine::Splash),
        vec![MESSAGES_ANSWER],
        reply_only.clone(),
        "go",
    )
    .await;
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert_eq!(
        messages[0]["thinking"],
        json!({"type": "adaptive"}),
        "{}",
        messages[0]
    );
    assert_eq!(
        messages[0]["output_config"],
        json!({"effort": "high"}),
        "{}",
        messages[0]
    );
    assert_eq!(messages[0]["max_tokens"], 4_000, "{}", messages[0]);

    // vLLM reasons by default, so it is sent no `thinking` here.
    let vllm = retry_bodies_with(
        BackendProtocol::Anthropic,
        Some(Engine::Vllm),
        vec![MESSAGES_ANSWER],
        reply_only.clone(),
        "go",
    )
    .await;
    assert!(vllm[0].get("thinking").is_none(), "{}", vllm[0]);
    assert_eq!(vllm[0]["output_config"], json!({"effort": "high"}));

    let chat = retry_bodies_with(
        BackendProtocol::OpenAi,
        Some(Engine::Splash),
        vec![ANSWER],
        reply_only,
        "go",
    )
    .await;
    assert_eq!(chat[0]["reasoning_effort"], "high", "{}", chat[0]);
    assert!(chat[0].get("thinking").is_none(), "{}", chat[0]);
    assert!(
        chat[0].get("thinking_token_budget").is_none(),
        "{}",
        chat[0]
    );
    assert_eq!(chat[0]["max_tokens"], 4_000, "{}", chat[0]);
}
