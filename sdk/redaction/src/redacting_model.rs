//! [`RedactingModel`]: the redaction pass as a [`Model`] decorator, for the
//! auxiliary requests capabilities make on their own.
//!
//! The agent's own request is scrubbed at its serialization boundary in the
//! run loop (`agent`'s request cycle). But a capability handed the live client
//! through `ModelScope::handle` — the permission gate's `auto`
//! classifier, `describe_image`'s vision call — builds and sends a request the
//! run loop never sees. Those requests carry agent-authored text (a tool's
//! serialized arguments, a question about a screenshot) that can echo a secret
//! from context, so they need the same pass. Doing it HERE, on the handle,
//! means every present and future caller of that handle is covered without
//! each having to remember to scrub — the same reason the main pass is a
//! boundary and not a peer hook.
//!
//! The scrub uses a fresh cache per request rather than the session's. That
//! cache is keyed by message position and identity for the agent's growing
//! history; an auxiliary request is a different, tiny message list, and
//! sharing the cache would have it truncate the main request's entries every
//! call. Redaction itself is identical either way — the cache is an
//! optimisation, not part of the policy.

use std::sync::Arc;

use async_trait::async_trait;
use model::{BoxStream, CompletionRequest, CompletionResponse, Model, ModelError};

/// A [`Model`] that scrubs each request's messages before forwarding it.
///
/// Forwards every metadata accessor to the inner model: the decorator must
/// be indistinguishable from what it wraps (provider, endpoint, settings,
/// effort levels), or a capability keying behaviour off those would see a
/// different model than the agent does.
pub struct RedactingModel {
    inner: Arc<dyn Model>,
}

impl RedactingModel {
    #[must_use]
    pub fn new(inner: Arc<dyn Model>) -> Self {
        Self { inner }
    }

    fn scrubbed(mut request: CompletionRequest) -> CompletionRequest {
        let hits = crate::scrub_messages(&mut request.messages);
        if hits > 0 {
            tracing::debug!(
                pattern_kinds = hits,
                "redacted secrets from auxiliary model request"
            );
        }
        request
    }
}

#[async_trait]
impl Model for RedactingModel {
    fn name(&self) -> &str {
        self.inner.name()
    }
    fn protocol(&self) -> Option<model::BackendProtocol> {
        self.inner.protocol()
    }
    fn provider(&self) -> Option<&model::ProviderName> {
        self.inner.provider()
    }
    fn system(&self) -> &'static str {
        self.inner.system()
    }
    fn endpoint(&self) -> &str {
        self.inner.endpoint()
    }
    fn engine_profile(&self) -> model::EngineProfile {
        self.inner.engine_profile()
    }
    fn limits(&self) -> model::ModelLimits {
        self.inner.limits()
    }
    fn memory_limit(&self, tokens: Option<usize>) {
        self.inner.memory_limit(tokens);
    }
    fn settings(&self) -> model::ModelSettings {
        self.inner.settings()
    }
    fn effort_levels(&self) -> &'static [&'static str] {
        self.inner.effort_levels()
    }
    fn effort_step(&self, level: &str) -> Option<model::EffortStep> {
        self.inner.effort_step(level)
    }
    async fn count_tokens(&self, request: &CompletionRequest) -> Option<usize> {
        // A count request leaves the machine too.
        self.inner
            .count_tokens(&Self::scrubbed(request.clone()))
            .await
    }
    async fn complete(&self, request: CompletionRequest) -> Result<CompletionResponse, ModelError> {
        self.inner.complete(Self::scrubbed(request)).await
    }
    fn stream(&self, request: CompletionRequest) -> BoxStream {
        self.inner.stream(Self::scrubbed(request))
    }
}

#[cfg(test)]
mod tests;
