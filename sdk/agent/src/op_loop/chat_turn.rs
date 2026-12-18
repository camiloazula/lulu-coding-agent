//! Serving `Chat` and `Retry`: a turn from its op to its record, the task
//! that runs it, and how a turn that made no answer is recorded.

use super::recorder::EventOut;
use std::ops::ControlFlow;

use crate::{SettledTurn, TurnError, TurnRecord, TurnRequest};
use capabilities_core::HistoryMaintenanceTrigger;
use model::Part;
use tokio::sync::mpsc;
use tracing::{warn, Instrument};

use super::{
    approval::approval_channel,
    events::{AgentErrorSource, AgentEvent},
    ops::AgentOp,
    turn_task::TurnTask,
};

use super::{
    interruption::{CompactionEnd, Interrupted, Shutdown, TurnTaskEnd},
    Agent,
};

/// The turn in flight: what joins it when it is cut short, and whether the
/// stop that cuts it follows a person's deny.
pub(super) struct ActiveTurn {
    /// Completion and cancellation cleanup for the active turn task. These
    /// live on Agent rather than the op loop's stack so out-of-band supervisor
    /// cancellation can still join the entire turn boundary.
    pub(super) completion: Option<tokio::sync::oneshot::Receiver<()>>,
    pub(super) cleanup: Option<capabilities_core::AsyncCleanupTracker>,
    /// The op that is aborting the active turn is the stop that follows a
    /// person's deny ([`AgentOp::CancelDenied`]), not a stop of the person's
    /// own, so the turn's background job is kept for the next message. Set
    /// as that op is handled and taken by the abort it causes; a plain
    /// `Cancel` never sets it.
    pub(super) denied_stop: bool,
}

/// Whether a turn waits for the load's reading of an engine known this way:
/// not for an official cloud, whose engine is known without one and whose
/// reading is a model list a turn does not need; yes for one found by
/// detection (or not yet found) and for one named in config, which still has
/// its window and effort levels read in that task.
fn waits_for(found: crate::bundle::model_facts::EngineFound) -> bool {
    use crate::bundle::model_facts::EngineFound;
    match found {
        EngineFound::NotDetected | EngineFound::Detected(_) | EngineFound::Configured(_) => true,
        EngineFound::OfficialCloud(_) => false,
    }
}

/// Tokio detaches a spawned task when its `JoinHandle` is dropped. Agent
/// supervisor cancellation instead needs the active model/tool future to be
/// cancelled with the op loop, so this guard aborts the task on every drop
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

/// What a turn sends: the expanded text and its images, and whether it is a
/// `/retry`.
struct TurnInput {
    text: String,
    images: Vec<Part>,
    retry: bool,
}

/// A turn while it runs: whose it is, its run, what it sent and its span. What
/// an end that records the turn unfinished needs.
struct RunningTurn<'a> {
    session_id: &'a str,
    run_id: String,
    input: TurnInput,
    span: &'a tracing::Span,
}

/// How a turn that made no answer ended, for the record the next message
/// resumes.
enum UnfinishedTurn<'a> {
    /// The user stopped it. `stopped_job` is the command of the background job
    /// that stop ended, when the run's own teardown did not journal it.
    Cancelled { stopped_job: Option<&'a str> },
    /// Its run failed.
    Errored,
}

impl Agent {
    /// Save a recorded turn through the bundle, record the result on the turn
    /// span, and tell the frontend.
    async fn save_and_report(
        &self,
        record: TurnRecord,
        turn_span: &tracing::Span,
        event_tx: &impl EventOut,
        context: &'static str,
    ) -> bool {
        // Instrument with `turn_span` so the save is a child of the turn, not
        // an orphan trace.
        let saved = self
            .bundle
            .save_turn(record)
            .instrument(turn_span.clone())
            .await;
        match saved {
            Some(Ok(id)) => {
                turn_span.record("session.id", id.as_str());
                let _ = event_tx
                    .send(AgentEvent::SessionSaved { session_id: id })
                    .await;
                true
            }
            // Session memory is the only copy of the conversation, so a
            // failed save loses this exchange; it is logged, not retried.
            Some(Err(error)) => {
                warn!(error = %error, "{context}");
                false
            }
            None => false,
        }
    }

    /// Build the one root span for a turn. Both the agent run (via the spawned
    /// task) and the trailing save are instrumented with it, so the whole turn
    /// lands in `MLflow` as a single trace rather than fragments. The raw
    /// (pre-expansion) `text` is recorded as the span input; `expanded` only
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
        if crate::trace_payloads_enabled() {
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

    /// Run one turn task to completion while multiplexing the agent's control
    /// ops. The turn runs on a separate task so the op loop can keep draining
    /// Cancel / Shutdown / `ApprovalResponse` while it streams; without this the
    /// loop would wedge on the `await` and `Cancel` would queue forever. The
    /// agent's tool approvals route through the approval channel on the turn's
    /// request (the permission capability's `before_tool` gate delegates to
    /// it), so the turn honours the same interactive mode throughout.
    ///
    /// On `Cancel` / `Shutdown` the task is aborted — dropping its future tree,
    /// which propagates through the agent's `AbortOnDrop` down to the live model
    /// stream, so the current call is dropped AND no further steps run.
    async fn drive_turn(
        &mut self,
        turn: TurnTask,
        op_rx: &mut mpsc::Receiver<AgentOp>,
        event_tx: &impl EventOut,
        turn_span: &tracing::Span,
    ) -> Result<TurnTaskEnd, Interrupted> {
        let tx_clone = event_tx.clone();
        self.turn.denied_stop = false;
        let (session_id, run_id) = (turn.request.session_id.clone(), turn.request.run_id.clone());
        let cleanup_tracker = turn.request.cleanup_tracker.clone();
        let (completion_tx, completion_rx) = tokio::sync::oneshot::channel();
        self.turn.completion = Some(completion_rx);
        self.turn.cleanup = Some(cleanup_tracker.clone());
        let mut chat_handle = AbortOnDropTask::new(tokio::spawn(
            async move {
                // Sender drop records completion even if this task is aborted
                // before its first poll.
                let _completion = completion_tx;
                turn.run(tx_clone.sink()).await
            }
            .instrument(turn_span.clone()),
        ));

        let disposition = match self.multiplex_busy(op_rx, &mut chat_handle, event_tx).await {
            // The task resolved on its own: either the agent produced an
            // outcome or the turn errored. A JoinError here (panic) is
            // distinct from the deliberate abort below.
            Ok(Ok(Ok(settled))) => Ok(TurnTaskEnd::Settled(settled)),
            Ok(Ok(Err(error))) => Ok(TurnTaskEnd::Failed(error)),
            Ok(Err(join_err)) if join_err.is_cancelled() => Err(Interrupted::Cancelled),
            Ok(Err(join_err)) => Ok(TurnTaskEnd::Panicked(join_err)),
            // User pressed Esc (or a `Cancel` op arrived). Abort the task so the
            // model stream is dropped; the agent stays alive for the next turn.
            // Await the aborted handle so the task is fully cancelled and its
            // events are drained before the caller emits the terminator — that's
            // what keeps the cancellation note race-free.
            Err(Interrupted::Cancelled) => {
                // The stop that follows a person's deny
                // (`AgentOp::CancelDenied`) is the deny ending the turn, not
                // a stop: the turn's job is kept, as a failed turn's is. Said
                // before the abort, so the run's own teardown sees it.
                if std::mem::take(&mut self.turn.denied_stop) {
                    self.bundle.note_run_denied(&session_id, &run_id);
                }
                chat_handle.abort();
                let _ = chat_handle.await;
                Err(Interrupted::Cancelled)
            }
            // Hard kill: abort so a wedged model doesn't keep the agent alive,
            // await the abort so its future tree has been dropped, then let the
            // caller end the op loop and tear down capability resources.
            Err(Interrupted::Shutdown) => {
                chat_handle.abort();
                let _ = chat_handle.await;
                Err(Interrupted::Shutdown)
            }
        };
        // On ordinary cancel/shutdown the handle has been awaited above. Wait
        // for cancellation-only after_turn/history work registered while the
        // task future was dropped before crossing the capability boundary.
        self.settle_cancelled_turn().await;
        disposition
    }

    /// Record a turn that ended without an answer through the bundle (the
    /// user request plus a cancelled or errored marker, both under the run's
    /// `run_id`), refresh the gauge, and save it, so the next message can
    /// resume it.
    async fn record_unfinished_turn(
        &self,
        ending: UnfinishedTurn<'_>,
        turn: RunningTurn<'_>,
        event_tx: &impl EventOut,
    ) {
        let RunningTurn {
            session_id,
            run_id,
            input: TurnInput { text, images, .. },
            span: turn_span,
        } = turn;
        let recorded = match ending {
            UnfinishedTurn::Cancelled { stopped_job } => {
                self.bundle
                    .record_cancelled_turn(session_id, &run_id, &text, images, stopped_job)
                    .await
            }
            UnfinishedTurn::Errored => {
                self.bundle
                    .record_errored_turn(session_id, &run_id, &text, images)
                    .await
            }
        };
        match recorded {
            Ok(record) => {
                Self::send_context_usage(record.context(), event_tx).await;
                self.save_and_report(
                    record,
                    turn_span,
                    event_tx,
                    "saving the transcript failed after an unfinished turn",
                )
                .await;
            }
            Err(error) => {
                warn!(error = %error, "could not read the conversation to record an unfinished turn");
            }
        }
    }

    /// The cause an out-of-memory problem shows: the server's own words (they
    /// say what to free), then, when the run learned a limit from the refusal
    /// and the budget can hold requests under it (the window is known), what
    /// lulu will do and how to make it last.
    fn out_of_memory_cause(&self, message: &str) -> String {
        let model = self.bundle.runner.model();
        let limits = model.limits();
        let bounded =
            capabilities_core::budget::WindowPlan::compute(&limits, &model.engine_profile())
                .is_bounded();
        let learned = limits
            .input
            .filter(|input| bounded && input.source == model::LimitSource::Memory);
        match learned {
            Some(input) => format!(
                "{}; {}",
                message.trim_end_matches(['.', ' ']),
                crate::present::memory_limit_learned(input.tokens)
            ),
            None => message.to_string(),
        }
    }

    /// Record a settled turn: the bundle appends its durable pair to the
    /// conversation, then the agent refreshes the context gauge, emits
    /// output-complete `Done`, saves through the bundle, runs the proactive
    /// auto-compaction trigger, and finally emits `TurnIdle`. The agent keeps
    /// no copy: once saved, session memory is the only place the conversation
    /// lives. Breaks with [`Shutdown`] iff a `Shutdown` arrived during
    /// auto-compaction.
    pub(super) async fn record_and_persist(
        &mut self,
        session_id: &str,
        settled: SettledTurn,
        turn_span: &tracing::Span,
        op_rx: &mut mpsc::Receiver<AgentOp>,
        event_tx: &impl EventOut,
    ) -> ControlFlow<Shutdown> {
        let (input_tokens, output_tokens) =
            (settled.usage().input_tokens, settled.usage().output_tokens);
        if crate::trace_payloads_enabled() {
            turn_span.record(
                "mlflow.spanOutputs",
                serde_json::json!({ "response": settled.output() })
                    .to_string()
                    .as_str(),
            );
        }
        let record = self.bundle.record_turn(settled).await;
        // Refresh the context-utilisation gauge now that this turn's pair is
        // recorded. The turn doesn't emit usage as it streams, so without
        // this the CLI gauge would only update on compaction / window change.
        Self::send_context_usage(record.context(), event_tx).await;
        let _ = event_tx
            .send(AgentEvent::Done {
                input_tokens,
                output_tokens,
            })
            .await;
        let stored = self
            .save_and_report(record, turn_span, event_tx, "saving the transcript failed")
            .await;
        // The engine may know the window better now that it served a request.
        self.reread_limits_after_turn(session_id, true);

        // Proactive auto-maintenance: at this idle boundary (turn done), hand
        // the saved conversation to the compaction capability, which decides
        // against its own threshold whether to compact, so a long session
        // degrades gracefully instead of hitting a hard context wall later.
        // Cancellable (Esc during the summary), and a no-op when no compaction
        // capability is loaded or the maintainer declines. Skipped when the
        // store does not hold this turn: the maintainer compacts what is
        // saved, and would spend a model call on a stale conversation.
        let maintenance = if stored {
            self.run_history_maintenance(
                session_id,
                HistoryMaintenanceTrigger::AutoAfterTurn,
                op_rx,
                event_tx,
            )
            .await
        } else {
            Ok(CompactionEnd::Unchanged)
        };
        match maintenance {
            Err(Interrupted::Shutdown) => return ControlFlow::Break(Shutdown),
            Ok(CompactionEnd::Failed { reason }) => {
                warn!(reason = %reason, "auto-compaction failed to shrink history");
            }
            Ok(
                CompactionEnd::Applied { .. }
                | CompactionEnd::Unavailable
                | CompactionEnd::Unchanged,
            )
            | Err(Interrupted::Cancelled) => {}
        }

        // Separate output completion (`Done`) from the true agent-idle
        // boundary. Frontends can render the answer immediately while keeping
        // queued commands and prompt locks parked until trailing persistence
        // and automatic compaction have settled.
        let _ = event_tx.send(AgentEvent::TurnIdle).await;

        ControlFlow::Continue(())
    }

    /// Run one `Chat` turn in `session_id` end-to-end, the delegating sibling
    /// of every other op arm: expand the input, build the turn span, drive the
    /// turn task (multiplexing control ops), and on a clean completion record
    /// and save it under the same id. Non-completion dispositions surface a
    /// CLI event and leave the saved conversation untouched, except a cancel
    /// or a failed run, which save the request with a marker. Breaks with
    /// [`Shutdown`] iff a `Shutdown` arrived mid-turn or during the trailing
    /// auto-compaction.
    pub(super) async fn run_chat_turn(
        &mut self,
        session_id: &str,
        text: String,
        attachments: Vec<Part>,
        op_rx: &mut mpsc::Receiver<AgentOp>,
        event_tx: &impl EventOut,
    ) -> ControlFlow<Shutdown> {
        let (expanded, text_images) = self.bundle.expand_input(&text).await;
        // Composer attachments (drag-drop chips) lead, then any images inlined
        // from `@path` mentions in the text.
        let mut images = attachments;
        images.extend(text_images);
        let turn_span = self.build_turn_span(session_id, &text, &expanded);
        let input = TurnInput {
            text: expanded,
            images,
            retry: false,
        };
        self.run_turn_of(session_id, input, turn_span, op_rx, event_tx)
            .await
    }

    /// Run `/retry` in `session_id`: the last question again, from scratch
    /// ([`crate::TurnRequest::retry`]), as a turn like any other. It is saved
    /// as already expanded, so it is not expanded again. With nothing to
    /// retry the turn ends at once with an error.
    pub(super) async fn run_retry_turn(
        &mut self,
        session_id: &str,
        op_rx: &mut mpsc::Receiver<AgentOp>,
        event_tx: &impl EventOut,
    ) -> ControlFlow<Shutdown> {
        let Some((question, images)) = self.bundle.retry_question(session_id).await else {
            return Self::fail_turn(
                event_tx,
                AgentErrorSource::Agent,
                "Nothing to retry: this conversation has no question yet.",
            )
            .await;
        };
        let turn_span = self.build_turn_span(session_id, &question, &question);
        let input = TurnInput {
            text: question,
            images,
            retry: true,
        };
        self.run_turn_of(session_id, input, turn_span, op_rx, event_tx)
            .await
    }

    /// Rebuild the bundle when a capability found tools after it was built
    /// (an MCP server's, discovered in the background), so this turn's request
    /// carries them. It runs between turns, before the turn starts, never
    /// during one. The rebuild takes the config and model the bundle already
    /// has; if it fails, the turn goes on with the tools it has.
    async fn refresh_stale_tools(&mut self, session_id: &str, event_tx: &impl EventOut) {
        if !self.bundle.tools_are_stale() {
            return;
        }
        let cfg = (*self.bundle.config).clone();
        match self.reload_from_config(cfg, &[], session_id).await {
            Ok(_) => {
                self.emit_after_rebuild(event_tx).await;
                self.emit_context_usage(session_id, event_tx).await;
                self.emit_slash_commands(session_id, event_tx).await;
            }
            Err(error) => {
                tracing::warn!(%error, "could not pick up tools found after the bundle was built");
            }
        }
    }

    /// The first turn after a load waits, up to `readings.first_wait`, for the
    /// load's reading of the engine (`schedule_model_metadata_preload`): an
    /// engine left to detection is found, and its window and effort levels
    /// read, by that background task, and a request built before it ends
    /// carries no thinking fields, no cap and no off switch. Later turns, a
    /// reading that ended, and an official cloud (known without a reading)
    /// never wait ([`waits_for`]); a reading still running when the bound
    /// passes goes on in the background, and the turn goes out as it is.
    async fn await_first_reading(&mut self) {
        if !std::mem::take(&mut self.readings.first_pending) {
            return;
        }
        let wait = self.readings.first_wait;
        let Some(task) = self.readings.task.as_mut() else {
            return;
        };
        if task.is_finished() {
            return;
        }
        let Some(model) = self
            .bundle
            .model
            .as_ref()
            .or(self.bundle.config.model.as_ref())
        else {
            return;
        };
        if !waits_for(crate::bundle::model_facts::ModelFacts::engine_of(
            model,
            &self.bundle.config,
        )) {
            return;
        }
        // Borrowed, not taken: a handle dropped here would detach the task,
        // and dropping the agent aborts it through `stop_model_metadata_preload`.
        if tokio::time::timeout(wait, task).await.is_ok() {
            // Finished: a handle must not be polled again (a later stop
            // awaits it). What it learned reaches the agent as
            // `ModelMetadataReady`, queued by the task itself.
            self.readings.task = None;
        }
    }

    /// The shared body of a chat turn and a retry: `input` is what the run
    /// sends.
    async fn run_turn_of(
        &mut self,
        session_id: &str,
        input: TurnInput,
        turn_span: tracing::Span,
        op_rx: &mut mpsc::Receiver<AgentOp>,
        event_tx: &impl EventOut,
    ) -> ControlFlow<Shutdown> {
        self.refresh_stale_tools(session_id, event_tx).await;
        self.await_first_reading().await;
        let (running, agent_turn) = self.open_turn(session_id, input, &turn_span, event_tx);
        let end = self
            .drive_turn(agent_turn, op_rx, event_tx, &turn_span)
            .await;
        self.drain_pending_approvals();
        match end {
            Ok(TurnTaskEnd::Settled(settled)) => {
                self.record_and_persist(session_id, settled, &turn_span, op_rx, event_tx)
                    .await
            }
            Ok(TurnTaskEnd::Failed(error)) => self.turn_failed(&error, running, event_tx).await,
            Ok(TurnTaskEnd::Panicked(error)) => Self::turn_panicked(&error, event_tx).await,
            Err(Interrupted::Cancelled) => self.turn_cancelled(running, event_tx).await,
            Err(Interrupted::Shutdown) => ControlFlow::Break(Shutdown),
        }
    }

    /// Open a turn: choose its run id, start recording it, and build the
    /// `TurnTask` that runs it, with the approval channel. It returns the
    /// running turn, which an end that records the turn reads, and the agent
    /// turn for `drive_turn` to drive.
    fn open_turn<'a>(
        &self,
        session_id: &'a str,
        input: TurnInput,
        turn_span: &'a tracing::Span,
        event_tx: &impl EventOut,
    ) -> (RunningTurn<'a>, TurnTask) {
        // The run tree, history/spill artifacts, and trailing save all key off
        // the id the op named. An empty id runs a turn that is neither loaded
        // nor saved.
        // lulu is one brain: a single agent with the full tool set runs the
        // whole turn. The bundle loads the session's conversation and derives
        // its capability context from the id.
        // Chosen here, not by the run, so a cancelled turn (whose run returns
        // nothing) is recorded under the same run id.
        let running = RunningTurn {
            session_id,
            run_id: crate::bundle::tool_offload::new_run_id(),
            input,
            span: turn_span,
        };
        // What the turn does is recorded for its session, under its run.
        event_tx.follow(session_id, &self.bundle);
        event_tx.begin(&running.run_id, !running.input.retry);
        // The interactive approval channel, rebuilt per turn from the
        // agent's stable event channel + pending map.
        let (approval, questions) = approval_channel(self, event_tx);
        let agent_turn = TurnTask {
            bundle: self.bundle.clone(),
            request: TurnRequest {
                session_id: session_id.to_string(),
                run_id: running.run_id.clone(),
                // Cloned because an unfinished turn records them too.
                text: running.input.text.clone(),
                images: running.input.images.clone(),
                approval,
                cleanup_tracker: capabilities_core::AsyncCleanupTracker::default(),
                retry: running.input.retry,
            },
            questions: Some(questions),
        };
        (running, agent_turn)
    }

    /// Where a failed turn's error comes from and the words it shows.
    fn failure_words(&self, error: &TurnError) -> (AgentErrorSource, String) {
        match error {
            // A session open in another lulu process says so.
            TurnError::Load(capabilities_core::MemoryError::Busy(_)) => (
                AgentErrorSource::Agent,
                crate::present::session_open_elsewhere().to_string(),
            ),
            TurnError::Load(_) => (AgentErrorSource::Agent, error.to_string()),
            // A server out of memory names its own problem, with the
            // server's words as the cause (they say what to free).
            TurnError::Agent(crate::RunError::Model(model::ModelError::ServerOutOfMemory {
                message,
                ..
            })) => (
                AgentErrorSource::OutOfMemory,
                self.out_of_memory_cause(message),
            ),
            TurnError::Agent(_) => (AgentErrorSource::Run, error.to_string()),
        }
    }

    /// End a turn whose run failed or whose conversation could not be loaded.
    async fn turn_failed(
        &mut self,
        error: &TurnError,
        turn: RunningTurn<'_>,
        event_tx: &impl EventOut,
    ) -> ControlFlow<Shutdown> {
        let (source, message) = self.failure_words(error);
        // A run that failed is recorded like a cancelled one, so the
        // next message resumes it. A conversation that could not be
        // loaded cannot be saved over.
        if source != AgentErrorSource::Agent {
            let session_id = turn.session_id;
            self.record_unfinished_turn(UnfinishedTurn::Errored, turn, event_tx)
                .await;
            // The request may still have loaded the model.
            self.reread_limits_after_turn(session_id, false);
        }
        Self::fail_turn(event_tx, source, message).await
    }

    /// End a turn the person stopped.
    ///
    /// The user pressed Esc: the turn task was aborted on purpose. By the time
    /// we get here the task is fully cancelled and its events are drained,
    /// so emitting the terminator now is race-free. `Cancel` tells the
    /// frontend to close the turn as a user stop, not an error; the
    /// message is plain so each frontend renders its own marker.
    async fn turn_cancelled(
        &mut self,
        turn: RunningTurn<'_>,
        event_tx: &impl EventOut,
    ) -> ControlFlow<Shutdown> {
        let session_id = turn.session_id;
        // Stop means stop: the turn's job ends with it, and so does
        // the job of the failed run this one resumed (one user turn).
        // The run loop's own teardown did so already; this closes the window
        // where the stop landed after the loop returned and before
        // the task ended.
        let ended = self.bundle.end_run_jobs(session_id, &turn.run_id).await;
        let stopped_job = ended.into_iter().next();
        if let Some(command) = &stopped_job {
            // The run's own teardown journals the job it ended; this
            // one is the stop's own, so it is journaled here.
            self.bundle
                .journal_stopped_job(session_id, &turn.run_id, command)
                .await;
        }
        let ending = UnfinishedTurn::Cancelled {
            stopped_job: stopped_job.as_deref(),
        };
        self.record_unfinished_turn(ending, turn, event_tx).await;
        self.reread_limits_after_turn(session_id, false);
        Self::fail_turn(event_tx, AgentErrorSource::Cancel, "Cancelled").await
    }

    /// End a turn whose task panicked: the conversation is left as it was.
    async fn turn_panicked(
        error: &tokio::task::JoinError,
        event_tx: &impl EventOut,
    ) -> ControlFlow<Shutdown> {
        warn!(error = %error, "turn task panicked mid-turn; preserving prior history");
        Self::fail_turn(
            event_tx,
            AgentErrorSource::Agent,
            "The turn was aborted by an internal error. Your conversation history is intact.",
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
        event_tx: &impl EventOut,
        source: AgentErrorSource,
        message: impl Into<String>,
    ) -> ControlFlow<Shutdown> {
        let _ = event_tx
            .send(AgentEvent::Error {
                message: message.into(),
                source,
            })
            .await;
        let _ = event_tx.send(AgentEvent::TurnIdle).await;
        ControlFlow::Continue(())
    }
}

#[cfg(test)]
mod tests {
    use super::waits_for;
    use crate::bundle::model_facts::EngineFound;
    use model::Engine;

    /// A turn waits for the load's reading wherever the engine is found by
    /// reading or named in config, and never for an official cloud.
    #[test]
    fn only_an_official_cloud_goes_without_waiting() {
        assert!(waits_for(EngineFound::NotDetected));
        assert!(waits_for(EngineFound::Detected(Engine::Vllm)));
        assert!(waits_for(EngineFound::Detected(Engine::Generic)));
        assert!(waits_for(EngineFound::Configured(Engine::Ollama)));
        assert!(!waits_for(EngineFound::OfficialCloud(Engine::Anthropic)));
        assert!(!waits_for(EngineFound::OfficialCloud(Engine::OpenAi)));
    }
}
