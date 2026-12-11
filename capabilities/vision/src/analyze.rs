//! The vision call behind `describe_image`: one image, one question, one
//! answer.
//!
//! Shape mirrors the permission gate's auto-mode classifier
//! (`capability-permission/src/auto.rs`), and for the same reason: this is a
//! SEPARATE, minimal completion request, not the agent's own turn. It carries
//! only the image and the question, advertises no tools, and cannot re-enter
//! the agent loop — so a tool result can never smuggle a tool call back in. It
//! goes through the run's live client (same endpoint, instrumented), so a
//! vision call appears in telemetry as an ordinary `gen_ai` span.
//!
//! Unlike the classifier, there is no safe default to fall back to: a failed
//! vision call has no answer, so every failure path returns `Err` and the tool
//! reports it as an error envelope. The one thing this must never do is invent
//! a description — an empty reply is a failure, not a blank answer.

use std::sync::Arc;
use std::time::Duration;

use model::{CompletionRequest, Message, Model, Part, StopReason, ToolChoice};

/// Ceiling on one vision call. Deliberately far longer than the auto-mode
/// classifier's 20s: that prompt is a few hundred tokens, while this one ships
/// a multi-megabyte image whose prefill dominates — a local vision server on
/// CPU routinely takes over a minute on a full-resolution screenshot. Past
/// this the call is abandoned and reported, never silently retried.
const VISION_TIMEOUT: Duration = Duration::from_mins(2);

/// Output cap for one description. Large enough to transcribe a screenshot's
/// error text or a diagram's labels, small enough that a looping model stops.
const MAX_DESCRIPTION_TOKENS: u32 = 1024;

/// What to ask when the caller supplies no question of its own.
pub(crate) const DEFAULT_QUESTION: &str =
    "Describe this image. If it contains text, code, or an error message, transcribe it.";

/// A completed vision call.
#[derive(Debug)]
pub(crate) struct Description {
    /// The model's answer, trimmed and known non-empty.
    pub text: String,
    /// The reply hit [`MAX_DESCRIPTION_TOKENS`], so the answer is cut short.
    /// Surfaced as a `Truncated` envelope rather than an `Ok` one, so the
    /// agent doesn't read a half-transcribed error message as the whole.
    pub truncated: bool,
}

/// Ask `model` about `image`. `Err` carries the model-facing failure detail.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) async fn describe(
    model: &Arc<dyn Model>,
    image: Part,
    question: &str,
) -> Result<Description, String> {
    let request = CompletionRequest {
        messages: vec![Message::user_with_images(
            instructions(question),
            vec![image],
        )],
        tools: Vec::new(),
        reasoning: None,
        max_tokens: Some(MAX_DESCRIPTION_TOKENS),
        tool_choice: ToolChoice::Auto,
    };

    let response = match tokio::time::timeout(VISION_TIMEOUT, model.complete(request)).await {
        Ok(Ok(response)) => response,
        // The provider's own error is the most useful thing to report: a model
        // that simply cannot see images answers with an InvalidRequest naming
        // that, which is exactly what the agent needs in order to stop trying.
        Ok(Err(e)) => return Err(format!("vision request failed: {e}")),
        Err(_) => {
            return Err(format!(
                "vision request timed out after {}s",
                VISION_TIMEOUT.as_secs()
            ))
        }
    };

    let text = response.message.text_content().trim().to_string();
    if text.is_empty() {
        // An empty reply is not a blank description — it is a model that
        // produced nothing (a thinking-only turn, a refusal, a text-only model
        // that ignored the image part). Reporting it as a successful empty
        // description would be a claim the agent could act on.
        return Err("the model returned no description".to_string());
    }
    Ok(Description {
        text,
        truncated: response.stop_reason == StopReason::MaxTokens,
    })
}

/// The vision prompt. Anchored on what is visible: this repo ships a grounding
/// capability that rejects unverified claims, and a hallucinated screenshot
/// description is precisely the kind of unfalsifiable "observation" that would
/// launder past it as tool evidence.
fn instructions(question: &str) -> String {
    format!(
        "You are looking at an image on behalf of a coding agent. Answer the \
         request below using only what is actually visible. Transcribe any \
         text, code, or error messages exactly as shown. If something is \
         unreadable, cropped, or simply not in the image, say so plainly \
         instead of guessing.\n\n\
         Request: {question}"
    )
}

/// Test doubles shared by this module's and `lib.rs`'s tests.
#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use model::{
        CompletionRequest, CompletionResponse, Message, Model, ModelError, StopReason, Usage,
    };

    /// A model that answers every call with a fixed reply and stop reason,
    /// counting the calls and keeping the most recent request for inspection.
    pub(crate) struct Scripted {
        reply: &'static str,
        stop_reason: StopReason,
        calls: AtomicUsize,
        seen: Mutex<Option<CompletionRequest>>,
    }

    impl Scripted {
        pub(crate) fn new(reply: &'static str, stop_reason: StopReason) -> Arc<Self> {
            Arc::new(Self {
                reply,
                stop_reason,
                calls: AtomicUsize::new(0),
                seen: Mutex::new(None),
            })
        }

        pub(crate) fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }

        pub(crate) fn last_request(&self) -> Option<CompletionRequest> {
            self.seen.lock().unwrap().clone()
        }
    }

    #[async_trait::async_trait]
    impl Model for Scripted {
        fn name(&self) -> &'static str {
            "scripted-vision"
        }
        async fn complete(&self, req: CompletionRequest) -> Result<CompletionResponse, ModelError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            *self.seen.lock().unwrap() = Some(req);
            Ok(CompletionResponse {
                message: Message::assistant_text(self.reply),
                usage: Usage::default(),
                stop_reason: self.stop_reason.clone(),
            })
        }
        fn stream(&self, _req: CompletionRequest) -> model::BoxStream {
            unreachable!("the vision call never streams")
        }
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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

        let req = model.last_request().unwrap();
        assert!(req.tools.is_empty(), "a vision call advertises no tools");
        assert_eq!(req.messages.len(), 1);
        let parts = &req.messages[0].parts;
        assert!(matches!(parts[0], Part::Text { .. }), "text leads");
        assert!(
            parts.iter().any(|p| matches!(p, Part::Image { .. })),
            "the image is attached"
        );
        assert!(req.messages[0]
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
                .unwrap_err();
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
                _req: CompletionRequest,
            ) -> Result<CompletionResponse, ModelError> {
                Err(ModelError::InvalidRequest {
                    status: 400,
                    body: "this model does not support image input".to_string(),
                })
            }
            fn stream(&self, _req: CompletionRequest) -> model::BoxStream {
                unreachable!()
            }
        }
        let model: Arc<dyn Model> = Arc::new(Failing);
        let err = describe(&model, image(), DEFAULT_QUESTION)
            .await
            .unwrap_err();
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
                _req: CompletionRequest,
            ) -> Result<CompletionResponse, ModelError> {
                std::future::pending().await
            }
            fn stream(&self, _req: CompletionRequest) -> model::BoxStream {
                unreachable!()
            }
        }
        let model: Arc<dyn Model> = Arc::new(Hangs);
        let err = describe(&model, image(), DEFAULT_QUESTION)
            .await
            .unwrap_err();
        assert!(err.contains("timed out"), "{err}");
    }
}
