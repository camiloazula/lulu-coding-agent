//! The stream's frames out of place, read by the three rules.

use std::sync::{Arc, Mutex};

use model::{CompletionRequest, Model, ModelError, StreamEvent, ToolChoice};
use tokio::sync::mpsc;

use super::super::Runner;
use super::*;

/// A model whose one stream is the frames it holds.
struct Frames(Mutex<Vec<StreamEvent>>);

#[async_trait::async_trait]
impl Model for Frames {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "frames"
    }
    async fn complete(
        &self,
        _request: CompletionRequest,
    ) -> Result<model::CompletionResponse, ModelError> {
        Err(ModelError::stream(
            model::StreamErrorKind::Provider,
            "unused",
            false,
        ))
    }
    fn stream(&self, _request: CompletionRequest) -> model::BoxStream {
        let frames = std::mem::take(&mut *self.0.lock().expect("frames lock"));
        Box::pin(futures::stream::iter(frames.into_iter().map(Ok)))
    }
}

/// What the reader makes of `frames`.
async fn read(frames: Vec<StreamEvent>) -> StreamOutcome {
    let runner = Runner::<(), String>::builder()
        .model_arc(Arc::new(Frames(Mutex::new(frames))))
        .build()
        .expect("a model");
    let (tx, _rx) = mpsc::channel::<RunEvent<String>>(64);
    let events = Events::new(tx);
    let request = CompletionRequest {
        messages: Vec::new(),
        tools: Vec::new(),
        reasoning: None,
        max_tokens: None,
        tool_choice: ToolChoice::Auto,
    };
    consume_stream(
        &runner.core,
        StreamAsk {
            request,
            think_limit: None,
            budget: StreamBudget::OFF,
            prior: "",
        },
        &tracing::Span::none(),
        &events,
    )
    .await
}

fn start(id: &str, name: &str) -> StreamEvent {
    StreamEvent::ToolCallStart {
        id: id.into(),
        name: name.into(),
    }
}

fn delta(id: &str, fragment: &str) -> StreamEvent {
    StreamEvent::ToolCallArgsDelta {
        id: id.into(),
        fragment: fragment.into(),
    }
}

fn end(id: &str) -> StreamEvent {
    StreamEvent::ToolCallEnd { id: id.into() }
}

/// The reader's three rules for frames out of place: a second start of a
/// call is ignored, arguments for a call that never started are dropped,
/// and an end that came before its call's start counts once it starts.
#[tokio::test]
async fn frames_out_of_place_are_read_by_the_three_rules() {
    let stream = read(vec![
        StreamEvent::TextDelta("Here.".into()),
        start("a", "read"),
        delta("a", "{}"),
        start("a", "write"),
        delta("b", r#"{"lost": true}"#),
        end("c"),
        start("c", "bash"),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: None,
        },
    ])
    .await;
    assert!(stream.result.is_ok());
    assert_eq!(
        stream.calls,
        [
            StreamedCall {
                id: "a".into(),
                name: "read".into(),
                args: "{}".into(),
                ended: false,
                text_at: 5,
            },
            StreamedCall {
                id: "c".into(),
                name: "bash".into(),
                args: String::new(),
                ended: true,
                text_at: 5,
            },
        ]
    );
}
