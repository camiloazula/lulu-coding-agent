use capabilities_core::HistoryMaintenanceTrigger;
use model::{Message, Part, Role};
use tokio::sync::mpsc;
use tracing::{warn, Instrument};

use crate::{
    at_expand::expand_at_refs,
    events::{EngineErrorSource, EngineEvent},
    ops::EngineOp,
    turn::{AgentTurn, TurnOutcome},
};

use super::{
    support::{BusyResult, CompactOutcome, TurnDisposition, TurnFlow},
    Engine,
};

/// Tokio detaches a spawned task when its `JoinHandle` is dropped. Engine
/// supervisor cancellation instead needs the active model/tool future to be
/// cancelled with the reactor, so this guard aborts the task on every drop
/// path (including out-of-band process shutdown).
struct AbortOnDropTask<T>(tokio::task::JoinHandle<T>);

impl<T> AbortOnDropTask<T> {
    fn new(task: tokio::task::JoinHandle<T>) -> Self {
        Self(task)
    }

    fn abort(&self) {
        self.0.abort();
    }
}

impl<T> std::future::Future for AbortOnDropTask<T> {
    type Output = Result<T, tokio::task::JoinError>;

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        std::pin::Pin::new(&mut self.0).poll(cx)
    }
}

impl<T> Drop for AbortOnDropTask<T> {
    fn drop(&mut self) {
        self.abort();
    }
}

impl Engine {
    /// Save `messages` as the durable conversation under `session_id` through
    /// the bundle's session memory. `None` when there is nothing to save
    /// under: an empty id, or no memory capability loaded. On success yields
    /// the id.
    pub(super) async fn persist_transcript(
        &self,
        session_id: &str,
        messages: &[Message],
        cwd: &str,
    ) -> Option<Result<String, capabilities_core::MemoryError>> {
        if session_id.is_empty() {
            return None;
        }
        let memory = self.bundle.session_memory()?;
        let model = self.bundle.model_label();
        Some(
            memory
                .save_transcript(session_id, messages, &model, cwd)
                .await
                .map(|()| session_id.to_string()),
        )
    }

    /// Record a persistence result on the turn span and tell the frontend.
    async fn report_persisted(
        saved: Option<Result<String, capabilities_core::MemoryError>>,
        turn_span: &tracing::Span,
        event_tx: &mpsc::Sender<EngineEvent>,
        context: &'static str,
    ) {
        match saved {
            Some(Ok(id)) => {
                turn_span.record("session.id", id.as_str());
                let _ = event_tx
                    .send(EngineEvent::SessionSaved { session_id: id })
                    .await;
            }
            Some(Err(error)) => warn!(error = %error, "{context}"),
            None => {}
        }
    }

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
    fn build_turn_span(&self, session_id: &str, text: &str, expanded: &str) -> tracing::Span {
        let turn_span = tracing::info_span!(
            "session.turn",
            session.id = tracing::field::Empty,
            session.model = %self.bundle.model_label(),
            turn.text_len = text.len(),
            turn.input_expanded = expanded != text,
            mlflow.spanInputs = tracing::field::Empty,
            mlflow.spanOutputs = tracing::field::Empty,
            mlflow.spanType = "AGENT",
        );
        // The prompt itself is exported only under `capture_payloads`, the
        // same flag that gates the model and tool spans' payloads.
        if agent::trace_payloads_enabled() {
            turn_span.record(
                "mlflow.spanInputs",
                serde_json::json!({ "message": text }).to_string().as_str(),
            );
        }
        if !session_id.is_empty() {
            turn_span.record("session.id", session_id);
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
    /// stream, so the current call is dropped AND no further steps run.
    async fn drive_turn(
        &mut self,
        turn: AgentTurn,
        op_rx: &mut mpsc::Receiver<EngineOp>,
        event_tx: &mpsc::Sender<EngineEvent>,
        turn_span: &tracing::Span,
    ) -> TurnDisposition {
        let tx_clone = event_tx.clone();
        let cleanup_tracker = turn.cleanup_tracker.clone();
        let (completion_tx, completion_rx) = tokio::sync::oneshot::channel();
        self.active_turn_completion = Some(completion_rx);
        self.active_turn_cleanup = Some(cleanup_tracker.clone());
        let mut chat_handle = AbortOnDropTask::new(tokio::spawn(
            async move {
                // Sender drop records completion even if this task is aborted
                // before its first poll.
                let _completion = completion_tx;
                turn.run(tx_clone).await
            }
            .instrument(turn_span.clone()),
        ));

        const BUSY: &str = "engine busy: finish or cancel the current turn first";
        let disposition = match self.multiplex_busy(op_rx, &mut chat_handle, BUSY).await {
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
            // await the abort so its future tree has been dropped, then let the
            // caller end the run loop and tear down capability resources.
            BusyResult::Shutdown => {
                chat_handle.abort();
                let _ = chat_handle.await;
                TurnDisposition::ShutdownRequested
            }
        };
        // On ordinary cancel/shutdown the handle has been awaited above. Wait
        // for cancellation-only after_turn/history work registered while the
        // task future was dropped before crossing the capability boundary.
        self.settle_cancelled_turn().await;
        disposition
    }

    async fn durable_assistant_response(&self, session_id: &str, response: &str) -> String {
        let window =
            capabilities_core::budget::effective_window(self.bundle.agent.model().as_ref());
        let threshold = agent::tool_offload::deliverable_offload_budget(window);
        let Some(layout) = self
            .bundle
            .session_memory()
            .filter(|_| !session_id.is_empty())
            .and_then(|memory| memory.layout(session_id))
        else {
            return response.to_string();
        };
        let workspace_dirs = self.bundle.workspace_dirs();
        let historical = || {
            (
                capabilities_core::spill::FreshnessBasis::Historical,
                Vec::new(),
            )
        };
        let evidence = if let Some(workspace) = workspace_dirs.first().cloned() {
            let journal_layout = layout.clone();
            tokio::task::spawn_blocking(move || {
                capabilities_core::history::read_events_nofollow(&workspace, &journal_layout)
                    .map(|events| capabilities_core::history::deliverable_evidence(&events))
            })
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_else(historical)
        } else {
            historical()
        };
        let artifact_run_id = agent::tool_offload::new_run_id();
        agent::tool_offload::spill_deliverable_in(agent::tool_offload::DeliverableOffloadRequest {
            workspace_dirs: &workspace_dirs,
            text: response,
            threshold,
            layout: &layout,
            run_id: &artifact_run_id,
            basis: evidence.0,
            derived_from: evidence.1,
        })
        .await
        .unwrap_or_else(|| response.to_string())
    }

    /// Record a cancelled turn: `history` (the conversation the turn started
    /// from) plus the user request and an interruption marker, saved through
    /// session memory under `session_id`. The aborted run returned no
    /// messages, so the pair carries only the conversation id.
    #[allow(
        clippy::too_many_arguments,
        reason = "the cancelled-turn record threads the session id, the prior history, \
                  the user text + images, cwd, span, and the event channel"
    )]
    pub(super) async fn record_cancelled_turn(
        &self,
        session_id: &str,
        mut history: Vec<Message>,
        text: &str,
        images: Vec<Part>,
        cwd: &std::path::Path,
        turn_span: &tracing::Span,
        event_tx: &mpsc::Sender<EngineEvent>,
    ) {
        const CANCELLED_TURN_MARKER: &str = "\
<turn_cancelled>
The previous assistant turn was cancelled by the user before completion. The user's request is preserved above for continuity, but no assistant answer was completed or saved. Any tool calls or shell commands from that interrupted turn may have partially executed.
</turn_cancelled>";

        let conversation_id: Option<std::sync::Arc<str>> =
            (!session_id.is_empty()).then(|| std::sync::Arc::from(session_id));
        history.push(
            Message::user_with_images(text.to_string(), images)
                .stamped(None, conversation_id.as_ref()),
        );
        history.push(
            Message::assistant_text(CANCELLED_TURN_MARKER).stamped(None, conversation_id.as_ref()),
        );
        self.emit_context_usage_for(session_id, &history, event_tx)
            .await;

        let cwd_str = cwd.to_string_lossy().to_string();
        let saved = self
            .persist_transcript(session_id, &history, &cwd_str)
            .instrument(turn_span.clone())
            .await;
        Self::report_persisted(
            saved,
            turn_span,
            event_tx,
            "saving the transcript failed after a cancelled turn",
        )
        .await;
    }

    /// Record a settled turn: append the durable pair taken from the turn's
    /// new messages (see [`durable_pair`]) to `history` (the conversation the
    /// turn started from), refresh the context gauge, emit output-complete
    /// `Done`, save the conversation under `session_id` through session
    /// memory, run the proactive auto-compaction trigger, and finally emit
    /// `TurnIdle`. Durable cross-turn history is the reconstructed pair
    /// stream built here; it intentionally excludes the agent's internal
    /// `ToolCall`/`ToolResult` transcript. The engine keeps no copy: once
    /// saved, session memory is the only place the conversation lives. Only
    /// ever called with a `Completed` outcome. Returns [`TurnFlow::Shutdown`]
    /// iff a `Shutdown` arrived during auto-compaction.
    #[allow(
        clippy::too_many_arguments,
        reason = "settled-turn recording threads the session id, the turn outcome, the \
                  prior history, the user text + images, cwd, span, and both channels — \
                  splitting would just scatter one cohesive step"
    )]
    pub(super) async fn record_and_persist(
        &mut self,
        session_id: &str,
        outcome: TurnOutcome,
        mut history: Vec<Message>,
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
        let TurnOutcome {
            output: response,
            usage,
            new_messages,
        } = outcome;
        let input_tokens = usage.input_tokens;
        let output_tokens = usage.output_tokens;

        let durable_response = self.durable_assistant_response(session_id, &response).await;

        let [user, answer] = durable_pair(session_id, new_messages, text, images, durable_response);
        history.push(user);
        history.push(answer);
        // Refresh the context-utilisation gauge now that this turn's messages
        // are recorded. The turn doesn't emit usage as it streams, so without
        // this the CLI gauge would sit at its initial `0%` forever — it only
        // otherwise updates on compaction / window change.
        self.emit_context_usage_for(session_id, &history, event_tx)
            .await;
        if agent::trace_payloads_enabled() {
            turn_span.record(
                "mlflow.spanOutputs",
                serde_json::json!({ "response": response })
                    .to_string()
                    .as_str(),
            );
        }

        let _ = event_tx
            .send(EngineEvent::Done {
                input_tokens,
                output_tokens,
            })
            .await;

        let cwd_str = cwd.to_string_lossy().to_string();
        // Persistence goes through the bundle's session memory, under the id
        // the op named. The durable pair comes from the turn's new messages;
        // the engine still invokes the save here until the record step leaves
        // the engine (roadmap PR 8). Instrument with `turn_span` so the save
        // is a child of the turn, not an orphan trace.
        let saved = self
            .persist_transcript(session_id, &history, &cwd_str)
            .instrument(turn_span.clone())
            .await;
        // Session memory is the only copy of the conversation, so a failed
        // save loses this exchange; it is logged, not retried.
        let stored = matches!(saved, Some(Ok(_)));
        Self::report_persisted(saved, turn_span, event_tx, "saving the transcript failed").await;

        // Proactive auto-maintenance: at this idle boundary (turn done), hand
        // the recorded conversation to the compaction capability, which decides
        // — against its own threshold — whether to compact so a long session
        // degrades gracefully instead of hitting a hard context wall on some
        // later turn. The engine no longer owns that decision; it just calls
        // here and commits a `Replace`. Same machinery + Compacted event as
        // `/compact`, cancellable (Esc during the summary), and a no-op when no
        // compaction capability is loaded or the maintainer declines. Skipped
        // when the store does not hold this turn: the maintainer compacts what
        // is saved, and would spend a model call on a stale conversation.
        let maintenance = if stored {
            self.run_history_maintenance(
                session_id,
                HistoryMaintenanceTrigger::AutoAfterTurn,
                op_rx,
                event_tx,
            )
            .await
        } else {
            CompactOutcome::Unchanged
        };
        match maintenance {
            CompactOutcome::Shutdown => return TurnFlow::Shutdown,
            CompactOutcome::Failed { reason } => {
                warn!(reason = %reason, "auto-compaction failed to shrink history");
            }
            CompactOutcome::Applied { .. }
            | CompactOutcome::Cancelled
            | CompactOutcome::Unavailable
            | CompactOutcome::Unchanged => {}
        }

        // Separate output completion (`Done`) from the true engine-idle
        // boundary. Frontends can render the answer immediately while keeping
        // queued commands and prompt locks parked until trailing persistence
        // and automatic compaction have settled.
        let _ = event_tx.send(EngineEvent::TurnIdle).await;

        TurnFlow::Continue
    }

    /// Run one `Chat` turn in `session_id` end-to-end, the delegating sibling
    /// of every other op arm: expand the input, build the turn span, load the
    /// session's conversation, drive the turn task (multiplexing control
    /// ops), and on a clean completion record + persist it under the same id.
    /// Non-completion dispositions surface a CLI event and leave the pre-turn
    /// history untouched. Returns [`TurnFlow::Shutdown`] iff a `Shutdown`
    /// arrived mid-turn or during the trailing auto-compaction.
    pub(super) async fn run_chat_turn(
        &mut self,
        session_id: &str,
        text: String,
        attachments: Vec<Part>,
        op_rx: &mut mpsc::Receiver<EngineOp>,
        event_tx: &mpsc::Sender<EngineEvent>,
    ) -> TurnFlow {
        // Primary workspace root drives @file resolution — same rule the
        // sandbox itself uses for relative paths.
        let workspace_dirs = self.bundle.workspace_dirs();
        let cwd = workspace_dirs
            .iter()
            .next()
            .cloned()
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let (expanded, text_images) = Self::expand_input(&text, &cwd).await;
        // Composer attachments (drag-drop chips) lead, then any images inlined
        // from `@path` mentions in the text.
        let mut images = attachments;
        images.extend(text_images);

        // The run tree, history/spill artifacts, and trailing save all key off
        // the id the op named. An empty id runs a turn that is neither loaded
        // nor saved.
        let turn_span = self.build_turn_span(session_id, &text, &expanded);

        // The prior conversation comes from session memory, the one store
        // that holds it; the engine keeps no copy between turns.
        let history = match self.load_history(session_id).await {
            Ok(history) => history,
            Err(error) => {
                return Self::fail_turn(
                    event_tx,
                    EngineErrorSource::Engine,
                    format!("failed to load the conversation: {error}"),
                )
                .await;
            }
        };

        // The prior exchange is the turn's history; the current user message is
        // appended to it only after the turn succeeds (the agent receives it
        // separately as the request), so it isn't seen twice. lulu is one
        // brain: a single agent with the full tool set runs the whole turn —
        // no orchestrator, no roles.
        let turn = AgentTurn {
            agent: self.bundle.agent.clone(),
            history: history.clone(),
            user_text: expanded.clone(),
            // Images inlined from the input (drop / @path), carried out-of-band
            // so the agent builds a multimodal request the provider sends as
            // real pixels. Cloned because `record_and_persist` needs them too.
            user_images: images.clone(),
            // The interactive approval channel the permission capability's gate
            // delegates to. Rebuilt per turn from the engine's stable event
            // channel + pending map.
            approval: self.approval_channel(event_tx),
            // The bundle derives the session's capability context (state,
            // memory, workspace roots) from the id on the op.
            context: self.bundle.session_context(session_id),
            cleanup_tracker: capabilities_core::AsyncCleanupTracker::default(),
        };

        // A completed turn records the final assistant answer. A cancelled turn
        // records the user request plus an explicit interruption marker so a
        // resumed conversation can continue coherently without pretending a
        // partial answer completed.
        let disposition = self.drive_turn(turn, op_rx, event_tx, &turn_span).await;
        self.drain_pending_approvals();
        let outcome = match disposition {
            TurnDisposition::Completed(outcome) => outcome,
            TurnDisposition::AgentError(e) => {
                return Self::fail_turn(event_tx, EngineErrorSource::Agent, e.to_string()).await;
            }
            // User pressed Esc: the turn task was aborted on purpose. By the time
            // we get here the task is fully cancelled and its events are drained,
            // so emitting the terminator now is race-free. `Cancel` tells the
            // frontend to close the turn as a user stop, not an error; the
            // message is plain so each frontend renders its own marker.
            TurnDisposition::Cancelled => {
                self.record_cancelled_turn(
                    session_id, history, &expanded, images, &cwd, &turn_span, event_tx,
                )
                .await;
                return Self::fail_turn(event_tx, EngineErrorSource::Cancel, "Cancelled").await;
            }
            TurnDisposition::Panicked(join_err) => {
                warn!(error = %join_err, "turn task panicked mid-turn; preserving prior history");
                return Self::fail_turn(
                    event_tx,
                    EngineErrorSource::Engine,
                    "The turn was aborted by an internal error. Your conversation history is intact.",
                )
                .await;
            }
            TurnDisposition::ShutdownRequested => return TurnFlow::Shutdown,
        };

        self.record_and_persist(
            session_id, outcome, history, &expanded, images, &cwd, &turn_span, op_rx, event_tx,
        )
        .await
    }

    /// End a turn that will not produce an answer: emit the error, then the
    /// `TurnIdle` boundary.
    ///
    /// `TurnIdle` is documented as *the* signal a frontend waits on before
    /// releasing its prompt lock and dispatching queued work, but every error,
    /// cancel and panic path used to return without it. No frontend actually
    /// hung: each one ALSO treats `Error` as terminal (the TUI calls
    /// `finish_stream()` from its error handler, ACP's `is_terminal_event`
    /// matches `TurnIdle | Error`, and the one-shot drain breaks on `Error`). So
    /// the documented invariant was simply unenforced — every frontend had to
    /// carry its own second terminator to stay unstuck, and one that trusted the
    /// contract alone would wait forever. Every terminal exit publishes the
    /// boundary now, exactly as the success path does, which is what lets a
    /// frontend rely on it.
    async fn fail_turn(
        event_tx: &mpsc::Sender<EngineEvent>,
        source: EngineErrorSource,
        message: impl Into<String>,
    ) -> TurnFlow {
        let _ = event_tx
            .send(EngineEvent::Error {
                message: message.into(),
                source,
            })
            .await;
        let _ = event_tx.send(EngineEvent::TurnIdle).await;
        TurnFlow::Continue
    }
}

/// The durable user/answer pair for a settled turn, taken from the run's new
/// messages so both keep the run and conversation ids they were stamped with.
///
/// The user message is the run's first message: the agent appends exactly the
/// expanded text plus images the model saw. The answer keeps the ids of the
/// run's last assistant message but carries `durable_response` (the filtered,
/// possibly spilled final text), never the tool calls the tail holds. If a
/// run ever returned no user message, the pair is rebuilt from `text` and
/// `images`, stamped with the session as its conversation.
fn durable_pair(
    session_id: &str,
    new_messages: Vec<Message>,
    text: &str,
    images: Vec<Part>,
    durable_response: String,
) -> [Message; 2] {
    let conversation_id: Option<std::sync::Arc<str>> =
        (!session_id.is_empty()).then(|| std::sync::Arc::from(session_id));
    let answer_ids = new_messages
        .iter()
        .rev()
        .find(|message| message.role == Role::Assistant)
        .map(|message| (message.run_id.clone(), message.conversation_id.clone()));
    let user = new_messages
        .into_iter()
        .next()
        .filter(|message| message.role == Role::User)
        .unwrap_or_else(|| {
            warn!("the turn returned no user message; rebuilding it from the request");
            Message::user_with_images(text.to_string(), images)
                .stamped(None, conversation_id.as_ref())
        });
    let (run_id, answer_conversation) =
        answer_ids.unwrap_or_else(|| (user.run_id.clone(), user.conversation_id.clone()));
    let answer = Message::assistant_text(durable_response)
        .stamped(run_id.as_ref(), answer_conversation.as_ref());
    [user, answer]
}
