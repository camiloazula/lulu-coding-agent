//! The vision call: the message it sends, cut, empty and failed replies, a stalled endpoint.

use super::test_support::Scripted;
use super::*;
use model::{CompletionResponse, ModelError};

fn image() -> Part {
    Part::Image {
        media_type: "image/png".into(),
        data: "AAAA".into(),
    }
}

/// The image and the question reach the model as one user message, with no
/// tools advertised — this call must not be able to start a tool loop.
#[tokio::test]
async fn sends_the_image_and_question_as_one_toolless_user_message() {
    let model = Scripted::new("a red button", StopReason::EndTurn);
    let handle: Arc<dyn Model> = model.clone();
    let out = describe(&handle, image(), "what is the button?")
        .await
        .unwrap();
    assert_eq!(out.text, "a red button");
    assert!(!out.truncated);

    let request = model.last_request().unwrap();
    assert!(
        request.tools.is_empty(),
        "a vision call advertises no tools"
    );
    assert_eq!(request.messages.len(), 1);
    let parts = &request.messages[0].parts;
    assert!(matches!(parts[0], Part::Text { .. }), "text leads");
    assert!(
        parts.iter().any(|part| matches!(part, Part::Image { .. })),
        "the image is attached"
    );
    assert!(request.messages[0]
        .text_content()
        .contains("what is the button?"));
}

/// A reply cut off at the token cap is flagged, not passed off as whole.
#[tokio::test]
async fn a_capped_reply_is_reported_as_truncated() {
    let model: Arc<dyn Model> = Scripted::new("error: cannot find sym", StopReason::MaxTokens);
    let out = describe(&model, image(), DEFAULT_QUESTION).await.unwrap();
    assert!(out.truncated);
}

/// An empty or whitespace-only reply is a failure, never a blank
/// description the agent might quote as an observation.
#[tokio::test]
async fn an_empty_reply_is_an_error_not_an_empty_description() {
    for reply in ["", "   \n\t "] {
        let model: Arc<dyn Model> = Scripted::new(reply, StopReason::EndTurn);
        let err = describe(&model, image(), DEFAULT_QUESTION)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("no description"), "{err}");
    }
}

/// A provider error is reported verbatim — a "this model has no vision"
/// `InvalidRequest` is exactly what tells the agent to stop retrying.
#[tokio::test]
async fn a_provider_error_is_reported() {
    struct Failing;
    #[async_trait::async_trait]
    impl Model for Failing {
        fn name(&self) -> &'static str {
            "failing"
        }
        async fn complete(
            &self,
            _request: CompletionRequest,
        ) -> Result<CompletionResponse, ModelError> {
            Err(ModelError::InvalidRequest {
                status: 400,
                body: "this model does not support image input".to_string(),
            })
        }
        fn stream(&self, _request: CompletionRequest) -> model::BoxStream {
            unreachable!()
        }
    }
    let model: Arc<dyn Model> = Arc::new(Failing);
    let err = describe(&model, image(), DEFAULT_QUESTION)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("does not support image input"), "{err}");
}

/// A stalled endpoint degrades to a reported timeout, never a hang.
#[tokio::test(start_paused = true)]
async fn a_stalled_endpoint_times_out() {
    struct Hangs;
    #[async_trait::async_trait]
    impl Model for Hangs {
        fn name(&self) -> &'static str {
            "hangs"
        }
        async fn complete(
            &self,
            _request: CompletionRequest,
        ) -> Result<CompletionResponse, ModelError> {
            std::future::pending().await
        }
        fn stream(&self, _request: CompletionRequest) -> model::BoxStream {
            unreachable!()
        }
    }
    let model: Arc<dyn Model> = Arc::new(Hangs);
    let err = describe(&model, image(), DEFAULT_QUESTION)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("timed out"), "{err}");
}
