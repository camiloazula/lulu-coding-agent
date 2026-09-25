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

    /// The conversation saved under the active session id, read from the
    /// bundle's session memory — the one store that holds it. Empty when there
    /// is no id, no memory capability, or nothing saved yet under the id (a
    /// reserved or adopted id before its first turn).
    pub(super) async fn load_history(&self) -> Result<Vec<Message>, MemoryError> {
        let (Some(session_id), Some(memory)) =
            (self.session_id.as_deref(), self.bundle.session_memory())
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
    /// and cannot drift from the real request path. The engine supplies only the
    /// hook run state it owns — session id, model, window, session state, and
    /// the dry-run flag — via a detached [`CapabilityContext`].
    async fn preview_next_request(&self, history: &[Message]) -> (Vec<Message>, Vec<ToolDef>) {
        let mut ctx = self.detached_context("context-preview");
        ctx.step = 1;
        ctx.dry_run = true;

        self.bundle.agent.preview_request(&ctx, history).await
    }

    /// An out-of-turn [`CoreCapabilityContext`] carrying the engine-owned
    /// state a capability may read outside a run: session id and state, the
    /// live model, provider, and window, and the workspace roots. Used for
    /// the `/context` dry run, headless slash commands, and `/status` rows.
    pub(super) fn detached_context(&self, run_id: &str) -> CoreCapabilityContext {
        let mut ctx = CoreCapabilityContext::detached();
        ctx.session_id = Arc::from(self.session_id.as_deref().unwrap_or(""));
        ctx.run_id = Arc::from(run_id);
        ctx.model_name = Arc::from(self.bundle.agent.model().name().to_string());
        ctx.provider = self.bundle.agent.model().provider();
        ctx.context_window = self.context_window();
        ctx.session_state = self.session_state.clone();
        ctx.workspace_dirs = self.bundle.workspace_dirs();
        ctx.session_memory = self.bundle.session_memory();
        ctx
    }

    /// `/context`-style breakdown of the next request after dry-running the
    /// capability request-edit pipeline, over the conversation in session
    /// memory. A store that cannot be read is logged and measured as empty.
    pub(super) async fn breakdown(&self) -> crate::context_report::ContextBreakdown {
        let history = self.load_history().await.unwrap_or_else(|error| {
            warn!(session.id = ?self.session_id, %error, "could not read the conversation for the context estimate");
            Vec::new()
        });
        self.breakdown_for(&history).await
    }

    /// [`Self::breakdown`] over a conversation the caller already holds (the
    /// record step's freshly extended history), without re-reading the store.
    pub(super) async fn breakdown_for(
        &self,
        history: &[Message],
    ) -> crate::context_report::ContextBreakdown {
        let (messages, tools) = self.preview_next_request(history).await;
        crate::context_report::build_breakdown_from_request(
            &messages,
            &tools,
            self.context_window(),
        )
    }
}
