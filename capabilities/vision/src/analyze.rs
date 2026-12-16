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

use model::{CompletionRequest, Message, Model, ModelError, Part, StopReason, ToolChoice};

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

/// Why the model gave no description: its words are what the model reads.
#[derive(Debug, thiserror::Error)]
pub(crate) enum VisionError {
    /// The provider's own error.
    #[error("vision request failed: {error}")]
    Request { error: ModelError },
    /// No answer within `after`.
    #[error("vision request timed out after {}s", .after.as_secs())]
    TimedOut { after: Duration },
    /// The reply had no text.
    #[error("the model returned no description")]
    NoDescription,
}

/// Ask `model` about `image`. `Err` carries the model-facing failure detail.
pub(crate) async fn describe(
    model: &Arc<dyn Model>,
    image: Part,
    question: &str,
) -> Result<Description, VisionError> {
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
        Ok(Err(error)) => return Err(VisionError::Request { error }),
        Err(_) => {
            return Err(VisionError::TimedOut {
                after: VISION_TIMEOUT,
            })
        }
    };

    let text = response.message.text_content().trim().to_string();
    if text.is_empty() {
        // An empty reply is not a blank description — it is a model that
        // produced nothing (a thinking-only turn, a refusal, a text-only model
        // that ignored the image part). Reporting it as a successful empty
        // description would be a claim the agent could act on.
        return Err(VisionError::NoDescription);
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

/// Test doubles shared by this module's tests and `tests.rs`.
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
        async fn complete(
            &self,
            request: CompletionRequest,
        ) -> Result<CompletionResponse, ModelError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            *self.seen.lock().unwrap() = Some(request);
            Ok(CompletionResponse {
                message: Message::assistant_text(self.reply),
                usage: Usage::default(),
                stop_reason: self.stop_reason.clone(),
            })
        }
        fn stream(&self, _request: CompletionRequest) -> model::BoxStream {
            unreachable!("the vision call never streams")
        }
    }
}

#[cfg(test)]
mod tests;
