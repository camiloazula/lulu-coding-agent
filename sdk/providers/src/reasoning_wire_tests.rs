//! The request bodies a reasoning instruction writes, today (#201): an effort
//! level goes out verbatim as the provider's own field, and `Off`, a `Capped`
//! with no level beside it and no instruction write no effort field at all. These pin the wire the
//! instruction replaced `thinking: Option<String>` without changing.

use futures::StreamExt;
use model::{CompletionRequest, Message, Model, Reasoning, ToolChoice};
use serde_json::{json, Value};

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

/// The levels the person declared for the provider in these tests: lulu offers
/// and sends an effort only for levels it can back (#356).
fn declared() -> Vec<String> {
    ["low", "medium", "high"].map(String::from).to_vec()
}

fn history_with_thinking() -> Vec<Message> {
    vec![
        Message::user("hi"),
        Message::new(
            model::Role::Assistant,
            vec![
                model::Part::Thinking {
                    content: "hmm".into(),
                    signature: String::new(),
                },
                model::Part::Text {
                    content: "hello".into(),
                },
            ],
        ),
        Message::user("again"),
    ]
}

/// The body one OpenAI-protocol request over `messages` sends.
async fn openai_body_of(messages: Vec<Message>, reasoning: Option<Reasoning>) -> Value {
    let (base_url, body) =
        crate::http::serve_sse_once_capturing_request("data: [DONE]\n\n".to_string()).await;
    let model = OpenAIProvider::with_base_url(base_url, "k")
        .model("m")
        .with_declared_effort_levels(declared());
    let req = CompletionRequest {
        messages,
        ..request(reasoning)
    };
    let _ = model.stream(req).next().await;
    serde_json::from_str(&body.await.expect("the request body")).expect("a JSON body")
}

async fn openai_body(reasoning: Option<Reasoning>) -> Value {
    openai_body_of(vec![Message::user("hi")], reasoning).await
}

/// The body one Anthropic-protocol request sends.
async fn anthropic_body(reasoning: Option<Reasoning>) -> Value {
    let (base_url, body) = crate::http::serve_sse_once_capturing_request(
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n".to_string(),
    )
    .await;
    let model = AnthropicProvider::with_base_url(base_url, "k")
        .model("m")
        .with_declared_effort_levels(declared());
    let _ = model.stream(request(reasoning)).next().await;
    serde_json::from_str(&body.await.expect("the request body")).expect("a JSON body")
}

/// The whole body of an OpenAI-protocol request: today's, with the effort
/// field only for an effort level.
fn openai_expected(effort: Option<&str>) -> Value {
    let mut body = json!({
        "model": "m",
        "messages": [{"role": "user", "content": "hi"}],
        "stream": true,
        "stream_options": {"include_usage": true},
        "max_tokens": 256,
    });
    if let Some(effort) = effort {
        body["reasoning_effort"] = json!(effort);
    }
    body
}

/// The whole body of an Anthropic-protocol request.
fn anthropic_expected(effort: Option<&str>) -> Value {
    let mut body = json!({
        "model": "m",
        "messages": [{"role": "user", "content": [{"type": "text", "text": "hi"}]}],
        "stream": true,
        "max_tokens": 256,
    });
    if let Some(effort) = effort {
        body["output_config"] = json!({"effort": effort});
    }
    body
}

#[tokio::test]
async fn an_effort_level_is_written_as_the_providers_own_field() {
    let effort = Some(Reasoning::Effort("high".into()));
    assert_eq!(
        openai_body(effort.clone()).await,
        openai_expected(Some("high"))
    );
    assert_eq!(
        anthropic_body(effort).await,
        anthropic_expected(Some("high"))
    );
}

#[tokio::test]
async fn off_capped_and_no_instruction_write_no_effort_field() {
    for reasoning in [None, Some(Reasoning::Off), Some(Reasoning::capped(512))] {
        assert_eq!(
            openai_body(reasoning.clone()).await,
            openai_expected(None),
            "{reasoning:?}"
        );
        assert_eq!(
            anthropic_body(reasoning.clone()).await,
            anthropic_expected(None),
            "{reasoning:?}"
        );
    }
}

/// Past thinking is replayed as `<thinking>` tags only while the request asks
/// the model to reason; under `Off` (and no instruction) it is plain text,
/// as it was under the old `None`.
#[tokio::test]
async fn past_thinking_is_replayed_only_while_reasoning_is_on() {
    let tagged = |body: &Value| body["messages"].to_string().contains("<thinking>");
    for (reasoning, expect_tagged) in [
        (None, false),
        (Some(Reasoning::Off), false),
        (Some(Reasoning::Effort("low".into())), true),
        (Some(Reasoning::capped(64)), true),
    ] {
        let body = openai_body_of(history_with_thinking(), reasoning.clone()).await;
        assert_eq!(tagged(&body), expect_tagged, "{reasoning:?}: {body}");
    }
}

/// Tags in a reply are split into thinking only while reasoning is on.
#[tokio::test]
async fn reply_tags_split_into_thinking_only_while_reasoning_is_on() {
    for (reasoning, splits) in [
        (None, false),
        (Some(Reasoning::Off), false),
        (Some(Reasoning::Effort("low".into())), true),
        (Some(Reasoning::capped(64)), true),
    ] {
        let sse = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"a<thinking>b</thinking>c\"},\"finish_reason\":null}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n",
        );
        let base_url = crate::http::serve_sse_once(sse).await;
        let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
        let events: Vec<model::StreamEvent> = model
            .stream(request(reasoning.clone()))
            .map(|event| event.expect("stream event"))
            .collect()
            .await;
        let thinking = events
            .iter()
            .any(|event| matches!(event, model::StreamEvent::ThinkingDelta(_)));
        assert_eq!(thinking, splits, "{reasoning:?}: {events:?}");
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
    assert_eq!(Reasoning::capped(8).effort(), None);
    assert!(Reasoning::capped(8).is_on());
    assert_eq!(Reasoning::capped(8).label(), "capped");
}

/// #356: with no levels declared for the provider (and none published or known
/// for the engine), lulu cannot back an effort, so none is written, on either
/// protocol; a level the protocol does not name is still refused, not dropped.
#[tokio::test]
async fn an_effort_level_nothing_backs_is_not_written() {
    let effort = Some(Reasoning::Effort("high".into()));
    let (base_url, body) =
        crate::http::serve_sse_once_capturing_request("data: [DONE]\n\n".to_string()).await;
    let model = OpenAIProvider::with_base_url(base_url, "k").model("m");
    let _ = model.stream(request(effort.clone())).next().await;
    let sent: Value = serde_json::from_str(&body.await.expect("body")).expect("json");
    assert_eq!(sent, openai_expected(None));

    let (base_url, body) = crate::http::serve_sse_once_capturing_request(
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n".to_string(),
    )
    .await;
    let model = AnthropicProvider::with_base_url(base_url, "k").model("m");
    let _ = model.stream(request(effort)).next().await;
    let sent: Value = serde_json::from_str(&body.await.expect("body")).expect("json");
    assert_eq!(sent, anthropic_expected(None));
}
