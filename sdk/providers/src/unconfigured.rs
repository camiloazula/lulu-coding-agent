use std::sync::Arc;

use model::{BoxStream, CompletionRequest, CompletionResponse, Model, ModelError};

/// Stands in for "no model has been selected yet" — a real state on a fresh
/// install, or after the `model:` key is removed from config.
///
/// Replaces an empty-string model id. That sentinel used to be routed through the
/// ordinary parser, which resolved `""` to *Anthropic with an empty model name*:
/// a fully-formed client aimed at nothing, whose failure surfaced much later as
/// whatever 400/404 the provider happened to return. Selection is now
/// [`model::ModelRef`], which has no empty value to construct, so the
/// unconfigured case gets its own type and says so on first use.
struct UnconfiguredModel {
    /// What every request reports back — why no provider can be reached.
    message: String,
}

const MESSAGE: &str = "no model is selected — choose one with /model (or set `model:` in config)";

#[async_trait::async_trait]
impl Model for UnconfiguredModel {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        ""
    }

    async fn complete(
        &self,
        _request: CompletionRequest,
    ) -> Result<CompletionResponse, ModelError> {
        Err(ModelError::request(&self.message))
    }

    fn stream(&self, _request: CompletionRequest) -> BoxStream {
        let message = self.message.clone();
        Box::pin(futures::stream::once(async move {
            Err(ModelError::request(message))
        }))
    }
}

/// The model handle to use when nothing is selected. Every request through it
/// fails with an actionable message instead of reaching a provider.
#[must_use]
pub fn unconfigured_model() -> Arc<dyn Model> {
    misconfigured_model(MESSAGE)
}

/// A handle for a selection whose configuration the resolver refused (for
/// example a cleartext `base_url` to a public host). Every request fails with
/// `message`, which names the fix, instead of reaching a provider.
#[must_use]
pub(crate) fn misconfigured_model(message: impl Into<String>) -> Arc<dyn Model> {
    Arc::new(UnconfiguredModel {
        message: message.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;

    /// `provider()` staying `None` is what keeps a capability from applying some
    /// provider's per-provider state (reasoning effort, say) to a selection that
    /// does not exist.
    #[test]
    fn unconfigured_model_claims_no_provider_and_no_window() {
        let model = unconfigured_model();
        assert_eq!(model.name(), "");
        assert_eq!(model.provider(), None);
        assert_eq!(model.limits().window_tokens(), 0);
    }

    #[tokio::test]
    async fn every_request_fails_with_an_actionable_message() {
        let model = unconfigured_model();
        let request = || CompletionRequest {
            messages: vec![model::Message::user("hi")],
            tools: Vec::new(),
            reasoning: None,
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };

        let error = model.complete(request()).await.unwrap_err();
        assert!(error.to_string().contains("/model"), "{error}");

        let error = model
            .stream(request())
            .next()
            .await
            .expect("one event")
            .unwrap_err();
        assert!(error.to_string().contains("/model"), "{error}");
    }
}
