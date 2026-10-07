//! The request bodies a reasoning instruction writes, today (#201): an effort
//! level goes out verbatim as the provider's own field, and `Off`, `Capped`
//! and no instruction write no effort field at all. These pin the wire the
//! instruction replaced `thinking: Option<String>` without changing.

use futures::StreamExt;
use model::{CompletionRequest, Message, Model, Reasoning, ToolChoice};
use serde_json::Value;

use crate::{AnthropicProvider, OpenAIProvider};

fn request(reasoning: Option<Reasoning>) -> CompletionRequest {
    CompletionRequest {
        messages: vec![Message::user("hi")],
        tools: Vec::new(),
        reasoning,
        max_tokens: Some(256),
        tool_choice: ToolChoice::Auto,
    }
}

/// The body one OpenAI-protocol request sends.
async fn openai_body(reasoning: Option<Reasoning>) -> Value {
    let (base_url, body) =
        crate::http::serve_sse_once_capturing_request("data: [DONE]\n\n".to_string()).await;
    let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
    let _ = model.stream(request(reasoning)).next().await;
    serde_json::from_str(&body.await.expect("the request body")).expect("a JSON body")
}

/// The body one Anthropic-protocol request sends.
async fn anthropic_body(reasoning: Option<Reasoning>) -> Value {
    let (base_url, body) = crate::http::serve_sse_once_capturing_request(
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n".to_string(),
    )
    .await;
    let model = AnthropicProvider::with_base_url(base_url, "k").model("m");
    let _ = model.stream(request(reasoning)).next().await;
    serde_json::from_str(&body.await.expect("the request body")).expect("a JSON body")
}

#[tokio::test]
async fn an_effort_level_is_written_as_the_providers_own_field() {
    let body = openai_body(Some(Reasoning::Effort("high".into()))).await;
    assert_eq!(body["reasoning_effort"], "high");
    let body = anthropic_body(Some(Reasoning::Effort("high".into()))).await;
    assert_eq!(body["output_config"]["effort"], "high");
}

#[tokio::test]
async fn off_capped_and_no_instruction_write_no_effort_field() {
    for reasoning in [None, Some(Reasoning::Off), Some(Reasoning::Capped(512))] {
        let body = openai_body(reasoning.clone()).await;
        assert!(
            body.get("reasoning_effort").is_none(),
            "{reasoning:?}: {body}"
        );
        let body = anthropic_body(reasoning.clone()).await;
        assert!(body.get("output_config").is_none(), "{reasoning:?}: {body}");
    }
}

#[test]
fn an_instruction_says_what_it_carries() {
    let effort = Reasoning::Effort("low".into());
    assert_eq!(effort.effort(), Some("low"));
    assert!(effort.is_on());
    assert_eq!(effort.label(), "low");
    assert_eq!(Reasoning::Off.effort(), None);
    assert!(!Reasoning::Off.is_on());
    assert_eq!(Reasoning::Off.label(), "off");
    assert_eq!(Reasoning::Capped(8).effort(), None);
    assert!(Reasoning::Capped(8).is_on());
    assert_eq!(Reasoning::Capped(8).label(), "capped");
}
