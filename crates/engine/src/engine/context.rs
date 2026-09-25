use std::sync::Arc;

use capabilities_core::{CapabilityContext as CoreCapabilityContext, MemoryError};
use model::{Message, ToolDef};
use tracing::warn;

use super::Engine;

impl Engine {
    /// The context-window size the engine sizes everything against: the active
    /// model's window, which already incorporates the per-model `context_window`
    /// config (set from `/model` settings). Drives the compact threshold, the
    /// `/context` report, and the gauge. `0` means the endpoint did not
    /// advertise a limit, so local hard-limit checks must remain disabled.
    pub(super) fn context_window(&self) -> usize {
        self.bundle.agent.model().context_window_tokens()
    }

    /// The conversation saved under `session_id`, read from the bundle's
    /// session memory — the one store that holds it. Empty when the id is
    /// empty, no memory capability is loaded, or nothing is saved yet under
    /// the id (a reserved id before its first turn).
    pub(super) async fn load_history(&self, session_id: &str) -> Result<Vec<Message>, MemoryError> {
        let Some(memory) = self
            .bundle
            .session_memory()
            .filter(|_| !session_id.is_empty())
        else {
            return Ok(Vec::new());
        };
        match memory.load_transcript(session_id).await {
            Err(MemoryError::NotFound(_)) => Ok(Vec::new()),
            loaded => loaded,
        }
    }

    /// Build the request working copy used by `/context` by dry-running the
    /// agent's OWN request assembly ([`agent::Agent::preview_request`]): system
    /// prompt, durable history, static tool defs, then every loaded capability's
    /// `before_request` on cloned data. Delegating to the agent (rather than
    /// re-deriving assembly here) keeps the gauge measuring what actually ships
    /// and cannot drift from the real request path. The context is the
    /// session's, as the bundle derives it from `session_id`, marked as a
    /// dry run.
    async fn preview_next_request(
        &self,
        session_id: &str,
        history: &[Message],
    ) -> (Vec<Message>, Vec<ToolDef>) {
        let mut ctx = self.detached_context(session_id, "context-preview");
        ctx.step = 1;
        ctx.dry_run = true;

        self.bundle.agent.preview_request(&ctx, history).await
    }

    /// An out-of-turn [`CoreCapabilityContext`] for `session_id`: the
    /// bundle's session context (session id and state, the live model,
    /// provider, and window, the workspace roots, session memory) labelled
    /// with `run_id`. Used for the `/context` dry run, headless slash
    /// commands, and `/status` rows.
    pub(super) fn detached_context(&self, session_id: &str, run_id: &str) -> CoreCapabilityContext {
        let mut ctx = self.bundle.session_context(session_id);
        ctx.run_id = Arc::from(run_id);
        ctx
    }

    /// `/context`-style breakdown of the next request in `session_id` after
    /// dry-running the capability request-edit pipeline, over the
    /// conversation in session memory. A store that cannot be read is logged
    /// and measured as empty.
    pub(super) async fn breakdown(
        &self,
        session_id: &str,
    ) -> crate::context_report::ContextBreakdown {
        let history = self.load_history(session_id).await.unwrap_or_else(|error| {
            warn!(session.id = session_id, %error, "could not read the conversation for the context estimate");
            Vec::new()
        });
        self.breakdown_for(session_id, &history).await
    }

    /// [`Self::breakdown`] over a conversation the caller already holds (the
    /// record step's freshly extended history), without re-reading the store.
    pub(super) async fn breakdown_for(
        &self,
        session_id: &str,
        history: &[Message],
    ) -> crate::context_report::ContextBreakdown {
        let (messages, tools) = self.preview_next_request(session_id, history).await;
        crate::context_report::build_breakdown_from_request(
            &messages,
            &tools,
            self.context_window(),
        )
    }
}
