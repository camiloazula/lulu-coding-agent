//! What an engine's thinking adapter writes on the wire, per API, and the
//! fail-soft retry (D4 and D13 of epic #218): oMLX's measured rows are
//! written, an engine with no recorded fact gets today's request, and an
//! engine that rejects the field gets the request once more without it.

use futures::StreamExt;
use model::{
    BackendProtocol, CompletionRequest, Engine, Message, Model, ModelError, Reasoning, StreamEvent,
    ToolChoice,
};
use serde_json::{json, Value};

use crate::{AnthropicProvider, OpenAIProvider};

const OPENAI_SSE: &str = concat!(
    "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":null}]}\n\n",
    "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
    "data: [DONE]\n\n",
);

const ANTHROPIC_SSE: &str = concat!(
    "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":1}}}\n\n",
    "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"ok\"}}\n\n",
    "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":1}}\n\n",
    "data: {\"type\":\"message_stop\"}\n\n",
);

fn request(reasoning: Option<Reasoning>) -> CompletionRequest {
    CompletionRequest {
        messages: vec![Message::user("hi")],
        tools: Vec::new(),
        reasoning,
        max_tokens: Some(256),
        tool_choice: ToolChoice::Auto,
    }
}

/// Run one OpenAI-protocol request against `responses` on an endpoint that
/// runs `engine` (`None`: an unknown server); the bodies the server saw and
/// the stream's events.
async fn openai_run(
    engine: Option<Engine>,
    responses: Vec<(u16, &'static str, String)>,
    reasoning: Option<Reasoning>,
) -> (Vec<Value>, Vec<Result<StreamEvent, ModelError>>) {
    let (base_url, mut seen) = crate::http::serve_scripted(responses).await;
    if let Some(engine) = engine {
        crate::engine::remember_engine(BackendProtocol::OpenAi, &base_url, engine);
    }
    let model = OpenAIProvider::with_base_url(&base_url, "k").model("m");
    let events: Vec<_> = model.stream(request(reasoning)).collect().await;
    let mut bodies = Vec::new();
    while let Ok(body) = seen.try_recv() {
        bodies.push(serde_json::from_str(&body).expect("a JSON body"));
    }
    (bodies, events)
}

async fn anthropic_run(
    engine: Option<Engine>,
    responses: Vec<(u16, &'static str, String)>,
    reasoning: Option<Reasoning>,
) -> (Vec<Value>, Vec<Result<StreamEvent, ModelError>>) {
    let (base_url, mut seen) = crate::http::serve_scripted(responses).await;
    if let Some(engine) = engine {
        crate::engine::remember_engine(BackendProtocol::Anthropic, &base_url, engine);
    }
    let model = AnthropicProvider::with_base_url(&base_url, "k").model("m");
    let events: Vec<_> = model.stream(request(reasoning)).collect().await;
    let mut bodies = Vec::new();
    while let Ok(body) = seen.try_recv() {
        bodies.push(serde_json::from_str(&body).expect("a JSON body"));
    }
    (bodies, events)
}

fn ok_openai() -> Vec<(u16, &'static str, String)> {
    vec![(200, "text/event-stream", OPENAI_SSE.to_string())]
}

fn ok_anthropic() -> Vec<(u16, &'static str, String)> {
    vec![(200, "text/event-stream", ANTHROPIC_SSE.to_string())]
}

/// oMLX, Chat Completions (measured 2026-10-05): off is the template flag
/// alone, with no effort hint and no top-level `enable_thinking`.
#[tokio::test]
async fn omlx_chat_completions_is_told_thinking_is_off_with_the_template_flag() {
    let (bodies, events) = openai_run(Some(Engine::Omlx), ok_openai(), Some(Reasoning::Off)).await;
    assert_eq!(bodies.len(), 1);
    assert_eq!(
        bodies[0]["chat_template_kwargs"],
        json!({"enable_thinking": false})
    );
    assert!(bodies[0].get("enable_thinking").is_none());
    assert!(bodies[0].get("reasoning_effort").is_none());
    assert!(events.iter().all(Result::is_ok), "{events:?}");
}

/// oMLX ignores the effort hint, so an effort level is sent as today: the
/// hint and no template flag.
#[tokio::test]
async fn omlx_chat_completions_keeps_todays_effort_request() {
    let (bodies, _) = openai_run(
        Some(Engine::Omlx),
        ok_openai(),
        Some(Reasoning::Effort("high".into())),
    )
    .await;
    assert_eq!(bodies[0]["reasoning_effort"], "high");
    assert!(bodies[0].get("chat_template_kwargs").is_none());
}

/// oMLX, Messages: `thinking: {type: disabled}` and `{type: enabled,
/// budget_tokens}`.
#[tokio::test]
async fn omlx_messages_is_told_thinking_is_off_and_how_much_it_may_use() {
    let (bodies, _) = anthropic_run(Some(Engine::Omlx), ok_anthropic(), Some(Reasoning::Off)).await;
    assert_eq!(bodies[0]["thinking"], json!({"type": "disabled"}));
    assert!(bodies[0].get("output_config").is_none());
    let (bodies, _) = anthropic_run(
        Some(Engine::Omlx),
        ok_anthropic(),
        Some(Reasoning::Capped(1_024)),
    )
    .await;
    assert_eq!(
        bodies[0]["thinking"],
        json!({"type": "enabled", "budget_tokens": 1_024})
    );
}

/// An engine with no recorded fact, or no engine known, sends today's
/// request for every instruction.
#[tokio::test]
async fn an_engine_with_no_recorded_fact_sends_todays_request() {
    for engine in [None, Some(Engine::Generic), Some(Engine::Vllm)] {
        for reasoning in [Reasoning::Off, Reasoning::Capped(64)] {
            let (bodies, _) = openai_run(engine, ok_openai(), Some(reasoning.clone())).await;
            assert!(
                bodies[0].get("chat_template_kwargs").is_none()
                    && bodies[0].get("reasoning_effort").is_none(),
                "{engine:?} {reasoning:?}: {}",
                bodies[0]
            );
            let (bodies, _) = anthropic_run(engine, ok_anthropic(), Some(reasoning.clone())).await;
            assert!(
                bodies[0].get("thinking").is_none() && bodies[0].get("output_config").is_none(),
                "{engine:?} {reasoning:?}: {}",
                bodies[0]
            );
        }
    }
}

/// Fail soft: an engine that answers 422 naming the field gets the request
/// once more without it, and the turn goes on.
#[tokio::test]
async fn a_rejected_thinking_field_is_retried_once_without_it() {
    let rejection = (
        422,
        "application/json",
        json!({"detail": "conflicting enable_thinking values"}).to_string(),
    );
    let mut responses = vec![rejection];
    responses.extend(ok_openai());
    let (bodies, events) = openai_run(Some(Engine::Omlx), responses, Some(Reasoning::Off)).await;
    assert_eq!(bodies.len(), 2, "one retry");
    assert!(bodies[0].get("chat_template_kwargs").is_some());
    assert!(
        bodies[1].get("chat_template_kwargs").is_none(),
        "the retry carries today's request: {}",
        bodies[1]
    );
    assert!(events.iter().all(Result::is_ok), "{events:?}");

    let rejection = (
        400,
        "application/json",
        json!({"error": {"message": "thinking: Extra inputs are not permitted"}}).to_string(),
    );
    let mut responses = vec![rejection];
    responses.extend(ok_anthropic());
    let (bodies, events) = anthropic_run(Some(Engine::Omlx), responses, Some(Reasoning::Off)).await;
    assert_eq!(bodies.len(), 2);
    assert!(bodies[0].get("thinking").is_some());
    assert!(bodies[1].get("thinking").is_none());
    assert!(events.iter().all(Result::is_ok), "{events:?}");
}

/// Any other 400 is the turn's error, not a reason to resend.
#[tokio::test]
async fn another_rejection_is_not_retried() {
    let other = vec![(
        400,
        "application/json",
        json!({"error": {"message": "max_tokens is too large"}}).to_string(),
    )];
    let (bodies, events) = openai_run(Some(Engine::Omlx), other, Some(Reasoning::Off)).await;
    assert_eq!(bodies.len(), 1);
    assert!(
        matches!(events.last(), Some(Err(ModelError::InvalidRequest { .. }))),
        "{events:?}"
    );
}
