//! What an engine's thinking adapter writes on the wire, per API, and the
//! fail-soft retry: oMLX's and vLLM's measured rows
//! are written, an engine with no recorded fact gets today's request, and an
//! engine that rejects the field gets the request once more without it.

use futures::StreamExt;
use model::{
    BackendProtocol, CompletionRequest, Engine, Message, Model, ModelError, Reasoning, StreamEvent,
    ToolChoice,
};
use serde_json::{json, Value};

use crate::{AnthropicProvider, OpenAIProvider};

mod engines;
mod levels;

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

type Responses = Vec<(u16, &'static str, String)>;

/// A path no other test's endpoint shares: the engine a test names is
/// remembered per endpoint for the whole process, and the server ignores the
/// path.
fn unique(root: &str) -> String {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    format!(
        "{root}/thinking-{}",
        NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    )
}

fn bodies_seen(mut seen: tokio::sync::mpsc::UnboundedReceiver<String>) -> Vec<Value> {
    let mut bodies = Vec::new();
    while let Ok(body) = seen.try_recv() {
        bodies.push(serde_json::from_str(&body).expect("a JSON body"));
    }
    bodies
}

/// Run one OpenAI-protocol request against `responses` on an endpoint that
/// runs `engine` (`None`: an unknown server) with a person's `extra_body`;
/// the bodies the server saw and the stream's events.
async fn openai_run_with(
    engine: Option<Engine>,
    responses: Responses,
    reasoning: Option<Reasoning>,
    extra: serde_json::Map<String, Value>,
) -> (Vec<Value>, Vec<Result<StreamEvent, ModelError>>) {
    let (root, seen) = crate::http::serve_scripted(responses).await;
    let base_url = unique(&root);
    if let Some(engine) = engine {
        crate::engine::remember_engine(BackendProtocol::OpenAi, &base_url, engine);
    }
    let model = OpenAIProvider::with_base_url(&base_url, "k")
        .model("m")
        .with_extra_body(extra);
    let events: Vec<_> = model.stream(request(reasoning)).collect().await;
    (bodies_seen(seen), events)
}

fn ok_openai() -> Vec<(u16, &'static str, String)> {
    vec![(200, "text/event-stream", OPENAI_SSE.to_string())]
}

fn ok_anthropic() -> Vec<(u16, &'static str, String)> {
    vec![(200, "text/event-stream", ANTHROPIC_SSE.to_string())]
}

fn extra(value: Value) -> serde_json::Map<String, Value> {
    value.as_object().expect("an object").clone()
}
