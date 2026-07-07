use capabilities_core::HistoryMaintenanceTrigger;
use model::{Message, Part};
use tokio::sync::mpsc;
use tracing::{warn, Instrument};

use crate::{
    at_expand::expand_at_refs,
    events::{EngineErrorSource, EngineEvent},
    ops::EngineOp,
    turn::{AgentTurn, TurnOutcome},
};

use super::{
    support::{new_session_id, BusyResult, CompactOutcome, TurnDisposition, TurnFlow},
    Engine,
};

impl Engine {
    /// Expand a user message's `@file` mentions against `cwd`. The expansion
    /// does synchronous disk I/O (and may read a few hundred KiB per mention),
    /// so it runs off the reactor on a blocking task — a slow/large file can't
    /// stall the engine's op loop. On a join failure the raw text is returned
    /// unexpanded.
    /// Returns the expanded text plus any images inlined as [`Part::Image`]
    /// (base64), out-of-band so a vision-capable model receives the pixels.
    async fn expand_input(text: &str, cwd: &std::path::Path) -> (String, Vec<Part>) {
        let text = text.to_string();
        let cwd = cwd.to_path_buf();
        let fallback = text.clone();
        tokio::task::spawn_blocking(move || expand_at_refs(&text, &cwd))
            .await
            .unwrap_or((fallback, Vec::new()))
    }

    /// Build the one root span for a turn. Both the agent run (via the spawned
    /// task) and the trailing `save_session` are instrumented with it, so the
    /// whole turn lands in `MLflow` as a single trace rather than fragments. The
    /// raw (pre-expansion) `text` is recorded as the span input; `expanded` only
    /// feeds the `input_expanded` flag.
    fn build_turn_span(&self, text: &str, expanded: &str) -> tracing::Span {
        let turn_span = tracing::info_span!(
            "session.turn",
            session.id = tracing::field::Empty,
            session.model = %self.bundle.model_name,
            turn.text_len = text.len(),
            turn.input_expanded = expanded != text,
            mlflow.spanInputs = tracing::field::Empty,
            mlflow.spanOutputs = tracing::field::Empty,
            mlflow.spanType = "AGENT",
        );
        turn_span.record(
            "mlflow.spanInputs",
            serde_json::json!({ "message": text }).to_string().as_str(),
        );
        if let Some(id) = self.session_id.as_deref() {
            turn_span.record("session.id", id);
        }
        turn_span
    }

    /// Run one turn task to completion while multiplexing the engine's control
    /// ops. The turn runs on a separate task so the run loop can keep draining
    /// Cancel / Shutdown / `ApprovalResponse` while it streams; without this the
    /// loop would wedge on the `await` and `Cancel` would queue forever. The
    /// agent's tool approvals route through the approval channel injected onto
    /// this turn's `CapabilityContext` (the permission capability's `before_tool`
    /// gate delegates to it), so the turn honours the same interactive mode
    /// throughout.
    ///
    /// On `Cancel` / `Shutdown` the task is aborted — dropping its future tree,
    /// which propagates through the agent's `AbortOnDrop` down to the live model
    /// stream, so the current call is dropped AND no further steps run. The
    /// pre-turn history stays untouched in `self.messages` (it's only appended on
    /// `Completed`), so every non-`Completed` disposition preserves it.
    async fn drive_turn(
        &mut self,
        turn: AgentTurn,
        op_rx: &mut mpsc::Receiver<EngineOp>,
        event_tx: &mpsc::Sender<EngineEvent>,
        turn_span: &tracing::Span,
    ) -> TurnDisposition {
        let tx_clone = event_tx.clone();
        let mut chat_handle = tokio::spawn(turn.run(tx_clone).instrument(turn_span.clone()));

        const BUSY: &str = "engine busy: finish or cancel the current turn first";
        match self.multiplex_busy(op_rx, &mut chat_handle, BUSY).await {
            // The task resolved on its own: either the agent produced an
            // outcome or its loop errored. A JoinError here (panic) is
            // distinct from the deliberate abort below.
            BusyResult::Completed(Ok(Ok(outcome))) => TurnDisposition::Completed(outcome),
            BusyResult::Completed(Ok(Err(e))) => TurnDisposition::AgentError(e),
            BusyResult::Completed(Err(join_err)) if join_err.is_cancelled() => {
                TurnDisposition::Cancelled
            }
            BusyResult::Completed(Err(join_err)) => TurnDisposition::Panicked(join_err),
            // User pressed Esc (or a `Cancel` op arrived). Abort the task so the
            // model stream is dropped; the engine stays alive for the next turn.
            // Await the aborted handle so the task is fully cancelled and its
            // events are drained before the caller emits the terminator — that's
            // what keeps the cancellation note race-free.
            BusyResult::Cancelled => {
                chat_handle.abort();
                let _ = chat_handle.await;
                TurnDisposition::Cancelled
            }
            // Hard kill: abort so a wedged model doesn't keep the engine alive,
            // then let the caller end the run loop.
            BusyResult::Shutdown => {
                chat_handle.abort();
                TurnDisposition::ShutdownRequested
            }
        }
    }

    async fn durable_assistant_response(&self, response: &str) -> String {
        let window =
            capabilities_core::budget::effective_window(self.bundle.agent.model().as_ref());
        let threshold = agent::tool_offload::offload_budget(window).saturating_mul(2);
        let Some(session_id) = self.session_id.as_deref() else {
            return response.to_string();
        };
        agent::tool_offload::spill_deliverable(
            response,
            threshold,
            session_id,
            &agent::tool_offload::new_run_id(),
        )
        .await
        .unwrap_or_else(|| response.to_string())
    }

    /// Record a settled turn into the engine's durable state: append the
    /// expanded user message plus final assistant answer to `self.messages`,
    /// refresh the context gauge, emit `Done`, persist the session, and run the
    /// proactive auto-compaction trigger. Durable cross-turn history is the
    /// reconstructed pair stream owned by this method; it intentionally excludes
    /// the agent's internal `ToolCall`/`ToolResult` transcript. Only ever called
    /// with a `Completed` outcome — the pre-turn history is mutated here and
    /// nowhere on the cancel/error paths. Returns [`TurnFlow::Shutdown`] iff a
    /// `Shutdown` arrived during auto-compaction.
    #[allow(
        clippy::too_many_arguments,
        reason = "settled-turn recording threads the turn outcome, the user text + \
                  images, cwd, span, and both channels — splitting would just scatter \
                  one cohesive step"
    )]
    pub(super) async fn record_and_persist(
        &mut self,
        outcome: TurnOutcome,
        text: &str,
        images: Vec<Part>,
        cwd: &std::path::Path,
        turn_span: &tracing::Span,
        op_rx: &mut mpsc::Receiver<EngineOp>,
        event_tx: &mpsc::Sender<EngineEvent>,
    ) -> TurnFlow {
        // Record the turn so the next one has cross-turn memory. The agent
        // already streamed its reply live, so the recorded response is the
        // assembled final text.
        let response = outcome.output;
        let input_tokens = outcome.usage.input_tokens;
        let output_tokens = outcome.usage.output_tokens;

        let durable_response = self.durable_assistant_response(&response).await;

        // Persist the same multimodal user message the model saw, including
        // `@` expansion, so images and expanded text stay in cross-turn memory
        // (with no images this is `Message::user`).
        self.messages
            .push(Message::user_with_images(text.to_string(), images));
        self.messages
            .push(Message::assistant_text(durable_response));
        // Refresh the context-utilisation gauge now that this turn's messages
        // are recorded. The turn doesn't emit usage as it streams, so without
        // this the CLI gauge would sit at its initial `0%` forever — it only
        // otherwise updates on compaction / window change.
        self.emit_context_usage(event_tx).await;
        turn_span.record(
            "mlflow.spanOutputs",
            serde_json::json!({ "response": response })
                .to_string()
                .as_str(),
        );

        let _ = event_tx
            .send(EngineEvent::Done {
                input_tokens,
                output_tokens,
            })
            .await;

        let model = self.bundle.model_name.clone();
        let cwd_str = cwd.to_string_lossy().to_string();
        // Instrument with `turn_span` so the save is a child of the turn, not a
        // separate orphan trace.
        match sessions::save_session(&self.messages, &model, &cwd_str, self.session_id.as_deref())
            .instrument(turn_span.clone())
            .await
        {
            Ok(id) => {
                turn_span.record("session.id", id.as_str());
                self.session_id = Some(id.clone());
                let _ = event_tx
                    .send(EngineEvent::SessionSaved { session_id: id })
                    .await;
            }
            Err(e) => {
                warn!(error = %e, "save_session failed");
            }
        }

        // Proactive auto-maintenance: at this idle boundary (turn done), hand
        // the recorded conversation to the compaction capability, which decides
        // — against its own threshold — whether to compact so a long session
        // degrades gracefully instead of hitting a hard context wall on some
        // later turn. The engine no longer owns that decision; it just calls
        // here and commits a `Replace`. Same machinery + Compacted event as
        // `/compact`, cancellable (Esc during the summary), and a no-op when no
        // compaction capability is loaded or the maintainer declines.
        match self
            .run_history_maintenance(HistoryMaintenanceTrigger::AutoAfterTurn, op_rx, event_tx)
            .await
        {
            CompactOutcome::Shutdown => return TurnFlow::Shutdown,
            CompactOutcome::Failed { reason } => {
                warn!(reason = %reason, "auto-compaction failed to shrink history");
            }
            CompactOutcome::Applied { .. }
            | CompactOutcome::Cancelled
            | CompactOutcome::Unavailable
            | CompactOutcome::Unchanged => {}
        }

        TurnFlow::Continue
    }

    /// Run one `Chat` turn end-to-end, the delegating sibling of every other
    /// op arm: expand the input, build the turn span, drive the turn task
    /// (multiplexing control ops), and on a clean completion record + persist
    /// it. Non-completion dispositions surface a CLI event and leave the
    /// pre-turn history untouched. Returns [`TurnFlow::Shutdown`] iff a
    /// `Shutdown` arrived mid-turn or during the trailing auto-compaction.
    pub(super) async fn run_chat_turn(
        &mut self,
        text: String,
        attachments: Vec<Part>,
        op_rx: &mut mpsc::Receiver<EngineOp>,
        event_tx: &mpsc::Sender<EngineEvent>,
    ) -> TurnFlow {
        // Primary workspace root drives @file resolution — same rule the
        // sandbox itself uses for relative paths.
        let cwd = capabilities_core::workspace_dirs()
            .into_iter()
            .next()
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let (expanded, text_images) = Self::expand_input(&text, &cwd).await;
        // Composer attachments (drag-drop chips) lead, then any images inlined
        // from `@path` mentions in the text.
        let mut images = attachments;
        images.extend(text_images);

        let turn_span = self.build_turn_span(&text, &expanded);

        // Ensure a stable session id up front: the run tree and the trailing
        // `save_session` key off the same id. (The engine used to mint it lazily
        // inside `save_session`; minting it here keeps the turn and the save in
        // agreement.)
        let session_id = self
            .session_id
            .clone()
            .unwrap_or_else(|| new_session_id(&cwd));
        self.session_id = Some(session_id);

        // The prior exchange is the turn's history; the current user message is
        // appended to `self.messages` only after the turn succeeds (the agent
        // receives it separately as the request), so it isn't seen twice. lulu is
        // one brain: a single agent with the full tool set runs the whole turn —
        // no orchestrator, no roles.
        let turn = AgentTurn {
            agent: self.bundle.agent.clone(),
            history: self.messages.clone(),
            user_text: expanded.clone(),
            // Images inlined from the input (drop / @path), carried out-of-band
            // so the agent builds a multimodal request the provider sends as
            // real pixels. Cloned because `record_and_persist` needs them too.
            user_images: images.clone(),
            // The interactive approval channel the permission capability's gate
            // delegates to. Rebuilt per turn from the engine's stable event
            // channel + pending map.
            approval: self.approval_channel(event_tx),
            session_id: self.session_id.clone().unwrap_or_default(),
            session_state: self.session_state.clone(),
        };

        // A non-`Completed` disposition leaves the pre-turn history untouched
        // (we only append on success) and surfaces the failure rather than
        // recording a half-finished turn.
        let disposition = self.drive_turn(turn, op_rx, event_tx, &turn_span).await;
        self.drain_pending_approvals();
        let outcome = match disposition {
            TurnDisposition::Completed(outcome) => outcome,
            TurnDisposition::AgentError(e) => {
                let _ = event_tx
                    .send(EngineEvent::Error {
                        message: e.to_string(),
                        source: EngineErrorSource::Agent,
                    })
                    .await;
                return TurnFlow::Continue;
            }
            // User pressed Esc: the turn task was aborted on purpose. By the time
            // we get here the task is fully cancelled and its events are drained,
            // so emitting the terminator now is race-free. `Cancel` tells the CLI
            // to render a clean note, not an error.
            TurnDisposition::Cancelled => {
                let _ = event_tx
                    .send(EngineEvent::Error {
                        message: "⊘ Cancelled.".into(),
                        source: EngineErrorSource::Cancel,
                    })
                    .await;
                return TurnFlow::Continue;
            }
            TurnDisposition::Panicked(join_err) => {
                warn!(error = %join_err, "turn task panicked mid-turn; preserving prior history");
                let _ = event_tx
                    .send(EngineEvent::Error {
                        message: "The turn was aborted by an internal error. Your conversation history is intact.".into(),
                        source: EngineErrorSource::Engine,
                    })
                    .await;
                return TurnFlow::Continue;
            }
            TurnDisposition::ShutdownRequested => return TurnFlow::Shutdown,
        };

        self.record_and_persist(
            outcome, &expanded, images, &cwd, &turn_span, op_rx, event_tx,
        )
        .await
    }
}
