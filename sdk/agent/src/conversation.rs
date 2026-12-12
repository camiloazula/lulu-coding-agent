//! The durable conversation of a session, reached through [`AgentBundle`].
//!
//! Session memory is the one store a conversation lives in between turns.
//! This layer is the only code that reads or writes it on a turn's behalf:
//! it loads the transcript saved under a session id, runs one turn of the
//! bundle's agent over it, and records the settled turn as a durable
//! user/final-assistant pair (tool calls and results never cross into durable
//! history). It also measures the next request for the context gauge,
//! prepares history-maintenance passes, and answers the session-identity
//! questions a frontend asks (reserve, open, clear).
//!
//! A caller drives it without holding messages: [`AgentBundle::run_turn`]
//! yields an opaque [`SettledTurn`], [`AgentBundle::record_turn`] turns it
//! into a [`TurnRecord`] whose context gauge the caller can publish, and
//! [`AgentBundle::save_turn`] saves it. Recording and saving are separate so
//! a caller can report output completion before persistence runs.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use capabilities_core::history::{self, RunDigest};
use capabilities_core::{
    AsyncCleanupTracker, HistoryMaintainer, HistoryMaintenanceContext, HistoryMaintenanceOutcome,
    HistoryMaintenanceTrigger, MemoryError, SessionMemory,
};
use model::{ApprovalProvider, DeferredCall, Message, Part, Role, ToolDef, Usage};
use thiserror::Error;
use tokio::sync::mpsc;
use tracing::warn;

use crate::context_report::{build_breakdown_from_request, ContextBreakdown};
use crate::runtime::{AgentError, RunEnd, RunEvent, RunRequest, TurnIncomplete};
use crate::stream_filter::StreamFilter;
use crate::text::trim_blank_lines;
use crate::{AgentBundle, CapabilityContext};

/// The assistant half of the durable pair a cancelled turn leaves behind, so a
/// resumed conversation continues coherently without pretending a partial
/// answer completed. After the fixed sentence it says what the run did
/// before the stop (the journal's finished calls, see [`what_it_did`]) and,
/// when the stop ended the run's background job, which one.
fn cancelled_turn_marker(digest: &RunDigest, stopped_job: Option<&str>) -> String {
    let job = stopped_job.map_or_else(String::new, |command| {
        format!("\n{}", stopped_job_sentence(command))
    });
    format!(
        "<turn_cancelled>\n\
         The previous assistant turn was cancelled by the user before completion. The user's request is preserved above for continuity, but no assistant answer was completed or saved. Any tool calls or shell commands from that interrupted turn may have partially executed.{job}{}\n\
         </turn_cancelled>",
        what_it_did(digest, "What it did before the stop:")
    )
}

/// The assistant half of the durable pair a failed turn leaves behind.
fn errored_turn_marker(digest: &RunDigest) -> String {
    format!(
        "<turn_errored>\n\
         The previous assistant turn failed with an error before completion. The user's request is preserved above, but no assistant answer was completed or saved. Any tool calls from that turn did run.{}\n\
         </turn_errored>",
        what_it_did(digest, "What it did before it failed:")
    )
}

/// The sentence for a background job a stop ended: said in the saved marker
/// and in the note a resumed turn starts with.
pub(crate) fn stopped_job_sentence(command: &str) -> String {
    let command: String = command.split_whitespace().collect::<Vec<_>>().join(" ");
    // The journal's line is cut already; a command that came from the board
    // (a stop that landed late) is cut here, the same way.
    let command = crate::runtime::truncate_job_command(&command);
    format!(
        "It had started a background job, `{}`; the stop killed it; do not wait for it.",
        capabilities_core::defang(&command)
    )
}

/// What the run did before it stopped, as a line break and the lines of
/// `digest` under `heading`; or, when the run made no call that finished,
/// the sentence that says so. Nothing when the journal held nothing of the
/// run (no journal: it is not known what ran).
fn what_it_did(digest: &RunDigest, heading: &str) -> String {
    if !digest.recorded {
        return String::new();
    }
    if digest.lines.is_empty() {
        return "\nIt made no tool call that finished.".to_string();
    }
    format!("\n{heading}\n{}", digest.list())
}

/// The assistant half of the durable pair an incomplete turn leaves behind:
/// the turn is marked unfinished, and the model's narration (which a small
/// model tends to copy on the next turn) is not kept as its answer.
fn incomplete_turn_marker(incomplete: &TurnIncomplete) -> String {
    format!(
        "<turn_incomplete reason=\"{}\">\nThe previous assistant turn stopped before finishing: \
         {}. No final answer was given; the user's request above is still open, and any tool \
         calls from that turn did run.\n</turn_incomplete>",
        incomplete.reason.as_str(),
        incomplete.detail(),
    )
}

/// The assistant half of the durable pair a turn leaves behind when it ended
/// incomplete with a report (the step limit, a loop of refused calls): the
/// report, as the model wrote it, then the marker that says the request is
/// still open.
fn incomplete_turn_with_report(report: &str, incomplete: &TurnIncomplete) -> String {
    let report = trim_blank_lines(report);
    if report.is_empty() {
        return incomplete_turn_marker(incomplete);
    }
    // The marker after a report does not say no answer was given: the report
    // is above it. And calls the model made after it was asked for the report
    // were held, so "every call did run" would be false of this turn.
    format!(
        "{report}\n\n<turn_incomplete reason=\"{}\">\nThe previous assistant turn stopped before \
         finishing: {}. The report above is what it found and did; the user's request above is \
         still open. The calls it made before the stop ran; a call it made after it was asked \
         for the report was held and did not run.\n</turn_incomplete>",
        incomplete.reason.as_str(),
        incomplete.detail(),
    )
}

/// One user turn in a session, as a caller hands it to
/// [`AgentBundle::run_turn`].
pub struct TurnRequest {
    /// The conversation the turn continues. Empty: a conversation that is
    /// neither loaded nor saved.
    pub session_id: String,
    /// The id the run stamps on every message it appends
    /// ([`tool_offload::new_run_id`](crate::tool_offload::new_run_id) makes
    /// one). The caller keeps it: a cancelled run returns nothing, and its
    /// record ([`AgentBundle::record_cancelled_turn`]) is stamped with it.
    pub run_id: String,
    /// The user's message, with `@file` mentions already expanded
    /// ([`AgentBundle::expand_input`]).
    pub text: String,
    /// Images carried out-of-band from `text` so the agent builds a
    /// multimodal request.
    pub images: Vec<Part>,
    /// The approval channel the permission capability's gate asks.
    pub approval: Arc<dyn ApprovalProvider>,
    /// Completion registry for cancellation-only async lifecycle hooks. A
    /// caller that may abort the turn keeps a clone and awaits it before its
    /// next boundary.
    pub cleanup_tracker: AsyncCleanupTracker,
    /// `/retry`: `text` is the last question ([`AgentBundle::retry_question`])
    /// run again from scratch. The model does not see that question's
    /// earlier attempts, and nothing is resumed. Otherwise the turn resumes
    /// the session's unfinished last turn, if there is one.
    pub retry: bool,
}

/// How a turn ended.
pub enum TurnEnd {
    /// The agent produced its answer; record it with
    /// [`AgentBundle::record_turn`].
    Settled(SettledTurn),
    /// The run stopped on tool calls that need a decision.
    Deferred(Vec<DeferredCall>),
}

/// Why a turn produced no end.
#[derive(Debug, Error)]
pub enum TurnError {
    /// The conversation saved under the session id could not be read.
    #[error("failed to load the conversation: {0}")]
    Load(MemoryError),
    /// The agent's run failed.
    #[error(transparent)]
    Agent(#[from] AgentError),
}

/// A turn whose answer is final but not yet recorded. Opaque: the durable
/// conversation it carries is only ever handed back to the bundle.
pub struct SettledTurn {
    session_id: String,
    /// The conversation the turn started from.
    history: Vec<Message>,
    text: String,
    images: Vec<Part>,
    /// Every message the run appended, user message first.
    new_messages: Vec<Message>,
    /// The final answer with leaked meta-tags filtered out; empty when the
    /// turn ended incomplete.
    output: String,
    /// Why the turn stopped before finishing, when it did.
    incomplete: Option<TurnIncomplete>,
    /// What the model reported when the turn ran out of steps
    /// ([`crate::IncompleteReason::has_report`]): its last message; empty for
    /// any other ending.
    report: String,
    /// The turn resumed an unfinished one: the message the model saw led
    /// with the recovery note, and the durable pair keeps the user's words.
    recovered: bool,
    usage: Usage,
}

impl SettledTurn {
    /// The final user-facing answer, filtered the same way as the live
    /// stream. Empty for an incomplete turn, which has no answer.
    #[must_use]
    pub fn output(&self) -> &str {
        &self.output
    }

    /// Why the turn stopped before finishing, or `None` when it answered.
    #[must_use]
    pub fn incomplete(&self) -> Option<&TurnIncomplete> {
        self.incomplete.as_ref()
    }

    #[must_use]
    pub fn usage(&self) -> &Usage {
        &self.usage
    }
}

/// A recorded turn ready to save: the conversation extended by the turn's
/// durable pair, and the context gauge measured over it.
pub struct TurnRecord {
    session_id: String,
    conversation: Vec<Message>,
    context: ContextBreakdown,
}

impl TurnRecord {
    /// The next request's size over the extended conversation.
    #[must_use]
    pub fn context(&self) -> &ContextBreakdown {
        &self.context
    }
}

/// A history-maintenance pass the bundle prepared: the session's sole
/// maintainer and the context naming the store that holds the conversation.
pub struct HistoryMaintenancePass {
    maintainer: Arc<dyn HistoryMaintainer>,
    ctx: HistoryMaintenanceContext,
}

impl HistoryMaintenancePass {
    /// Run the pass. The maintainer reads the transcript, decides, and saves
    /// any rewrite back in one atomic save; dropping this future mid-pass
    /// leaves either the old conversation or the whole rewrite.
    pub async fn run(&self) -> HistoryMaintenanceOutcome {
        self.maintainer.maintain(&self.ctx).await
    }
}

impl AgentBundle {
    /// The primary workspace root: where `@file` mentions resolve and the cwd
    /// recorded with a saved transcript.
    #[must_use]
    pub fn primary_workspace(&self) -> PathBuf {
        self.workspace_dirs()
            .first()
            .cloned()
            .unwrap_or_else(|| PathBuf::from("."))
    }

    /// Expand a user message's `@file` mentions against the primary workspace
    /// root, off the reactor. Returns the expanded text plus any images
    /// inlined as [`Part::Image`].
    pub async fn expand_input(&self, text: &str) -> (String, Vec<Part>) {
        crate::at_expand::expand_input(text, &self.primary_workspace()).await
    }

    /// The context-window size everything is sized against: the active
    /// model's window, which already incorporates the per-model
    /// `context_window` config. `0` means the endpoint did not advertise one.
    #[must_use]
    pub fn context_window(&self) -> usize {
        self.runner.model().limits().window_tokens()
    }

    fn memory(&self) -> Result<Arc<dyn SessionMemory>, String> {
        self.session_memory()
            .ok_or_else(|| "session memory is unavailable: no memory capability is loaded".into())
    }

    /// Mint a fresh session id for a conversation in `cwd` and hold its
    /// writer lock, until the agent moves to another session.
    pub async fn reserve_session_id(&self, cwd: &Path) -> Result<String, String> {
        self.memory()?
            .reserve_session_id(cwd)
            .await
            .map_err(|error| error.to_string())
    }

    /// Open the session saved under `session_id`: check that its conversation
    /// exists and reads, restore it from the archive, then take its writer
    /// lock, which lets go of the one the agent held. A session another lulu
    /// process holds is not opened (`present::session_open_elsewhere`).
    /// Opening a session takes it out of the archive: the words of the
    /// restore (`Restored <title>`) when it was archived, else `None`. This is
    /// the one place every frontend opens a session through, so none can open
    /// an archived session and leave it archived while it takes turns. A
    /// restore that fails fails the open. An open that fails leaves the lock
    /// the agent held as it was.
    pub async fn open_session(&self, session_id: &str) -> Result<Option<String>, String> {
        let memory = self.memory()?;
        // Read and restore first: an open that fails lets go of nothing.
        memory
            .load_transcript(session_id)
            .await
            .map_err(|error| crate::present::memory_failure(&error))?;
        let restored = match crate::sessions::restore_if_archived(memory.as_ref(), session_id).await
        {
            Some(crate::sessions::Outcome::Failed(words)) => return Err(words),
            Some(restored) => Some(restored.words().to_string()),
            None => None,
        };
        // Taking the lock lets go of the session the agent held before.
        memory
            .hold_session(session_id)
            .await
            .map_err(|error| crate::present::memory_failure(&error))?;
        Ok(restored)
    }

    /// The agent moved to no session (`keep` `None`, a `NewSession`) or to
    /// `keep`: let go of the writer lock of every other session it holds
    /// (`docs/design/sessions.md`, "One agent writes a session").
    pub fn let_go_sessions(&self, keep: Option<&str>) {
        if let Some(memory) = self.session_memory() {
            memory.let_go_sessions(keep);
        }
    }

    /// Delete everything session memory holds for `session_id`: the
    /// transcript and the session's workspace state. Nothing to do for an
    /// empty id or without a memory capability; a session that was never
    /// saved is already empty.
    pub async fn clear_session(&self, session_id: &str) -> Result<(), String> {
        if session_id.is_empty() {
            return Ok(());
        }
        let Some(memory) = self.session_memory() else {
            return Ok(());
        };
        memory
            .delete_session(session_id)
            .await
            .map(|_| ())
            .map_err(|error| match error {
                MemoryError::Busy(_) => crate::present::session_open_elsewhere().to_string(),
                error => format!("Could not clear the saved conversation: {error}"),
            })
    }

    /// The conversation saved under `session_id`. Empty when the id is empty,
    /// no memory capability is loaded, or nothing is saved yet under the id
    /// (a reserved id before its first turn).
    async fn load_history(&self, session_id: &str) -> Result<Vec<Message>, MemoryError> {
        let Some(memory) = self.session_memory().filter(|_| !session_id.is_empty()) else {
            return Ok(Vec::new());
        };
        match memory.load_transcript(session_id).await {
            Err(MemoryError::NotFound(_)) => Ok(Vec::new()),
            loaded => loaded,
        }
    }

    /// How many messages are saved under `session_id` (`0` when none, or when
    /// the store cannot be read).
    pub async fn saved_message_count(&self, session_id: &str) -> usize {
        self.load_history(session_id)
            .await
            .map_or(0, |history| history.len())
    }

    /// Run one turn of the agent in `request.session_id`: load the saved
    /// conversation, run the agent over it with the session's capability
    /// context, and forward every intermediate event to `events`. After an
    /// unfinished turn the run resumes it (see [`recovery`]). The returned
    /// [`SettledTurn`] carries the filtered answer; nothing is saved until it
    /// is recorded and saved.
    pub async fn run_turn(
        &self,
        request: TurnRequest,
        events: Option<mpsc::Sender<RunEvent<String>>>,
    ) -> Result<TurnEnd, TurnError> {
        let TurnRequest {
            session_id,
            run_id,
            text,
            images,
            approval,
            cleanup_tracker,
            retry,
        } = request;
        // The turn is saved under the session's writer lock: taken before the
        // run, so a turn of a session open in another lulu process fails
        // before it runs rather than at its save.
        if let Some(memory) = self.session_memory().filter(|_| !session_id.is_empty()) {
            memory
                .hold_session(&session_id)
                .await
                .map_err(TurnError::Load)?;
        }
        let history = self
            .load_history(&session_id)
            .await
            .map_err(TurnError::Load)?;
        let plan = self
            .turn_plan(&session_id, &history, retry, (&text, &images))
            .await;
        let recovered = plan.recovery.is_some();
        // The run and the turn it resumes are one user turn: a stop of the
        // run ends the jobs of every run of it, not only its own.
        if let Some(recovery) = &plan.recovery {
            self.join_turn_jobs(&session_id, &run_id, &recovery.runs);
        }
        let mut ctx = self.session_context(&session_id);
        ctx.run_id = Arc::from(run_id);
        ctx.approval = approval;
        ctx.set_cleanup_tracker(cleanup_tracker);

        // A slow hook's word reaches the frontend as a run event, in the
        // order it was said, while the run goes on.
        let mut words = events.as_ref().map(|_| {
            let (status, words) = capabilities_core::HookStatus::channel();
            ctx.hook_status = Some(status);
            words
        });
        let result = {
            let mut request = RunRequest::prompt(&text)
                .images(images.clone())
                .history(plan.view.as_deref().unwrap_or(&history))
                .events_opt(events.clone());
            if let Some(recovery) = plan.recovery {
                request = request.recovery(recovery);
            }
            let run = self.runner.run_request(ctx, request);
            tokio::pin!(run);
            loop {
                tokio::select! {
                    result = &mut run => break result,
                    Some(label) = async {
                        match words.as_mut() {
                            Some(words) => words.recv().await,
                            None => std::future::pending().await,
                        }
                    } => {
                        if let Some(events) = &events {
                            let _ = events.send(RunEvent::HookRunning { label }).await;
                        }
                    }
                }
            }
        };
        // The word a hook took back as the run ended.
        if let (Some(words), Some(events)) = (words.as_mut(), &events) {
            while let Ok(label) = words.try_recv() {
                let _ = events.send(RunEvent::HookRunning { label }).await;
            }
        }
        let result = result?;
        // A turn may compact the saved conversation inside itself (see
        // `runtime::in_turn_compaction`): it is recorded onto what is saved
        // now, not onto the copy loaded before the run. Nothing else writes
        // the store meanwhile: the op loop is serial and `/compact` waits for
        // an idle session.
        let history = match self.load_history(&session_id).await {
            Ok(saved) => saved,
            Err(error) => {
                warn!(session.id = %session_id, %error, "could not read the conversation after the turn; recording it onto the one it started from");
                history
            }
        };
        Ok(match result.end {
            RunEnd::Output(output) => TurnEnd::Settled(SettledTurn {
                session_id,
                history,
                text,
                images,
                new_messages: result.new_messages,
                // The streamed deltas were filtered live; clean the assembled
                // answer the same way before it is recorded.
                output: trim_blank_lines(&filter_text(&output)).to_string(),
                incomplete: None,
                report: String::new(),
                recovered,
                usage: result.usage,
            }),
            // Settled like an answer, so it is recorded and saved, but marked:
            // the narration it streamed is not kept as the answer.
            RunEnd::Incomplete(incomplete) => TurnEnd::Settled(SettledTurn {
                session_id,
                history,
                text,
                images,
                report: if incomplete.reason.has_report() {
                    last_assistant_text(&result.new_messages)
                } else {
                    String::new()
                },
                new_messages: result.new_messages,
                output: String::new(),
                incomplete: Some(incomplete),
                recovered,
                usage: result.usage,
            }),
            RunEnd::Deferred(calls) => TurnEnd::Deferred(calls),
        })
    }

    /// Record a settled turn: append its durable pair (see [`durable_pair`])
    /// to the conversation it started from and measure the next request over
    /// the result. An oversized answer is spilled to an artifact and the
    /// durable copy keeps its head, a marker, and its tail.
    pub async fn record_turn(&self, settled: SettledTurn) -> TurnRecord {
        let SettledTurn {
            session_id,
            mut history,
            text,
            images,
            new_messages,
            output,
            incomplete,
            report,
            recovered,
            usage: _,
        } = settled;
        let durable_response = match incomplete {
            Some(incomplete) => incomplete_turn_with_report(&report, &incomplete),
            None => {
                self.durable_assistant_response(&session_id, trim_blank_lines(&output))
                    .await
            }
        };
        let [mut user, answer] = durable_pair(
            &session_id,
            new_messages,
            &text,
            images.clone(),
            durable_response,
        );
        if recovered {
            user = recovery::own_words(&user, &text, images);
        }
        history.push(user);
        history.push(answer);
        self.turn_record(session_id, history).await
    }

    /// Record a cancelled turn: the saved conversation plus the user request
    /// and an interruption marker. The aborted run returned no messages, so
    /// the pair is stamped from the request: `run_id` is the id the turn's
    /// [`TurnRequest`] gave its run, and the session is the conversation.
    /// `stopped_job` is the command of a background job the stop ended that
    /// the journal does not say so of (a stop that landed after the run's own
    /// teardown); the marker names the journal's job, else this one.
    /// Fails only when the saved conversation cannot be read, in which case
    /// nothing may be saved over it.
    pub async fn record_cancelled_turn(
        &self,
        session_id: &str,
        run_id: &str,
        text: &str,
        images: Vec<Part>,
        stopped_job: Option<&str>,
    ) -> Result<TurnRecord, MemoryError> {
        self.record_unfinished_turn(session_id, run_id, text, images, |digest, job| {
            cancelled_turn_marker(digest, job.or(stopped_job))
        })
        .await
    }

    /// Record a turn whose run failed, the way a cancelled one is recorded:
    /// the request and a marker saying it failed, so the question is kept
    /// for the next message to resume and for `/retry`.
    pub async fn record_errored_turn(
        &self,
        session_id: &str,
        run_id: &str,
        text: &str,
        images: Vec<Part>,
    ) -> Result<TurnRecord, MemoryError> {
        self.record_unfinished_turn(session_id, run_id, text, images, |digest, _| {
            errored_turn_marker(digest)
        })
        .await
    }

    /// The request and a marker for a turn that ended without an answer.
    /// `marker` writes the marker from what the run's finished calls were
    /// (the journal's, read here: the aborted run returned no messages) and
    /// the job its stop ended, when it ended one.
    async fn record_unfinished_turn(
        &self,
        session_id: &str,
        run_id: &str,
        text: &str,
        images: Vec<Part>,
        marker: impl FnOnce(&RunDigest, Option<&str>) -> String,
    ) -> Result<TurnRecord, MemoryError> {
        let mut history = self.load_history(session_id).await?;
        let journal = self.journal(session_id).await;
        let runs = [run_id.to_string()];
        let marker = marker(
            &history::run_digest(&journal, &runs),
            history::stopped_job(&journal, &runs),
        );
        let conversation_id: Option<Arc<str>> =
            (!session_id.is_empty()).then(|| Arc::from(session_id));
        let run_id: Option<Arc<str>> = (!run_id.is_empty()).then(|| Arc::from(run_id));
        history.push(
            crate::text::user_message("", text, images)
                .stamped(run_id.as_ref(), conversation_id.as_ref()),
        );
        history.push(
            Message::assistant_text(marker).stamped(run_id.as_ref(), conversation_id.as_ref()),
        );
        Ok(self.turn_record(session_id.to_string(), history).await)
    }

    async fn turn_record(&self, session_id: String, conversation: Vec<Message>) -> TurnRecord {
        let context = self.breakdown_for(&session_id, &conversation).await;
        TurnRecord {
            session_id,
            conversation,
            context,
        }
    }

    /// Save a recorded turn as the durable conversation under its session id.
    /// `None` when there is nothing to save under: an empty id, or no memory
    /// capability loaded. On success yields the id. Session memory is the
    /// only copy of the conversation, so a failed save loses the exchange.
    pub async fn save_turn(&self, record: TurnRecord) -> Option<Result<String, MemoryError>> {
        if record.session_id.is_empty() {
            return None;
        }
        let memory = self.session_memory()?;
        let cwd = self.primary_workspace().to_string_lossy().to_string();
        Some(
            memory
                .save_transcript(
                    &record.session_id,
                    &record.conversation,
                    &self.model_label(),
                    &cwd,
                )
                .await
                .map(|()| record.session_id),
        )
    }

    /// The final answer as it is kept in durable history: spilled to a
    /// session artifact (with provenance from the session's events journal)
    /// when it exceeds the deliverable budget, unchanged otherwise.
    async fn durable_assistant_response(&self, session_id: &str, response: &str) -> String {
        let threshold = capabilities_core::budget::effective_plan(self.runner.model().as_ref())
            .deliverable_offload_chars;
        let Some(layout) = self
            .session_memory()
            .filter(|_| !session_id.is_empty())
            .and_then(|memory| memory.layout(session_id))
        else {
            return response.to_string();
        };
        let workspace_dirs = self.workspace_dirs();
        // An unreadable journal is no evidence: the answer is historical.
        let evidence = history::deliverable_evidence(&self.journal(session_id).await);
        let artifact_run_id = crate::tool_offload::new_run_id();
        crate::tool_offload::spill_deliverable_in(crate::tool_offload::DeliverableOffloadRequest {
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

    /// `/context`-style breakdown of the next request in `session_id`, over
    /// the conversation saved under it. A store that cannot be read is logged
    /// and measured as empty.
    pub async fn context_breakdown(&self, session_id: &str) -> ContextBreakdown {
        let history = self.load_history(session_id).await.unwrap_or_else(|error| {
            warn!(session.id = session_id, %error, "could not read the conversation for the context estimate");
            Vec::new()
        });
        self.breakdown_for(session_id, &history).await
    }

    async fn breakdown_for(&self, session_id: &str, history: &[Message]) -> ContextBreakdown {
        let (messages, tools, suffix) = self.preview_next_request(session_id, history).await;
        let breakdown = build_breakdown_from_request(
            &messages,
            &tools,
            self.context_window(),
            capabilities_core::budget::effective_plan(self.runner.model().as_ref()),
            &suffix,
        )
        .with_saved(
            history,
            self.history_maintainer()
                .and_then(|maintainer| maintainer.estimate(history)),
        );
        // No session (the startup gauge asks for `""`): nothing has been
        // reported yet, and `session_context("")` would keep a state forever.
        if session_id.is_empty() {
            return breakdown;
        }
        let count = capabilities_core::budget::RequestCount::for_session(
            &self.session_context(session_id).session_state,
        );
        breakdown.counted(&count, self.runner.model().name())
    }

    /// Dry-run the agent's own request assembly
    /// ([`crate::Runner::preview_request`]) over `history` with the session's
    /// context marked as a dry run, so the gauge measures what actually ships.
    async fn preview_next_request(
        &self,
        session_id: &str,
        history: &[Message],
    ) -> (Vec<Message>, Vec<ToolDef>, String) {
        let mut ctx: CapabilityContext = self.detached_context(session_id, "context-preview");
        ctx.step = 1;
        ctx.dry_run = true;
        self.runner.preview_request_parts(&ctx, history).await
    }

    /// Prepare one history-maintenance pass over `session_id` for `trigger`.
    /// `Err(Unavailable)` when no compaction capability is loaded;
    /// `Err(Failed)` when there is no session memory to compact. The pass
    /// carries the request-shaped estimate the maintainer measures its
    /// auto-threshold against.
    pub async fn history_maintenance(
        &self,
        session_id: &str,
        trigger: HistoryMaintenanceTrigger,
    ) -> Result<HistoryMaintenancePass, HistoryMaintenanceOutcome> {
        let Some(maintainer) = self.history_maintainer() else {
            return Err(HistoryMaintenanceOutcome::Unavailable);
        };
        let memory = self.memory().map_err(HistoryMaintenanceOutcome::Failed)?;
        let cwd = self.primary_workspace();
        let ctx = HistoryMaintenanceContext {
            trigger,
            session_id: Arc::from(session_id),
            memory,
            model_label: Arc::from(self.model_label()),
            cwd: Arc::from(cwd.to_string_lossy().as_ref()),
            model: self.runner.model().clone(),
            limits: self.runner.model().limits(),
            engine_profile: self.runner.model().engine_profile(),
            used_tokens: self.maintenance_size(session_id).await,
        };
        Ok(HistoryMaintenancePass { maintainer, ctx })
    }

    /// The size the maintainer measures its auto-threshold against: the
    /// counted next request, or, close to the compaction trigger, the
    /// engine's own count of it, which rebases the session's counter.
    async fn maintenance_size(&self, session_id: &str) -> usize {
        let history = self.load_history(session_id).await.unwrap_or_else(|error| {
            warn!(session.id = session_id, %error, "could not read the conversation for the context estimate");
            Vec::new()
        });
        let (messages, tools, suffix) = self.preview_next_request(session_id, &history).await;
        let estimate = build_breakdown_from_request(
            &messages,
            &tools,
            self.context_window(),
            capabilities_core::budget::effective_plan(self.runner.model().as_ref()),
            &suffix,
        );
        if session_id.is_empty() {
            return estimate.used_tokens;
        }
        let session = self.session_context(session_id);
        let count = capabilities_core::budget::RequestCount::for_session(&session.session_state);
        let model = self.runner.model();
        let counted = estimate.clone().counted(&count, model.name()).used_tokens;
        // The window_plan the compaction maintainer decides on: the model's limits.
        let window_plan = capabilities_core::budget::WindowPlan::compute(
            &model.limits(),
            &model.engine_profile(),
        );
        if !window_plan.near(counted, window_plan.compact_trigger) {
            return counted;
        }
        crate::runtime::exact_count::exact_count(
            model.as_ref(),
            &count,
            model::CompletionRequest {
                messages,
                tools,
                reasoning: None,
                max_tokens: None,
                tool_choice: model::ToolChoice::Auto,
            },
            estimate.used_tokens,
            Some(&session.session_state),
        )
        .await
        .unwrap_or(counted)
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
    let conversation_id: Option<Arc<str>> = (!session_id.is_empty()).then(|| Arc::from(session_id));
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
            crate::text::user_message("", text, images).stamped(None, conversation_id.as_ref())
        });
    let (run_id, answer_conversation) =
        answer_ids.unwrap_or_else(|| (user.run_id.clone(), user.conversation_id.clone()));
    let answer = Message::assistant_text(durable_response)
        .stamped(run_id.as_ref(), answer_conversation.as_ref());
    [user, answer]
}

/// The text of the last assistant message, filtered as an answer is: the
/// report a turn that ran out of steps ended on.
fn last_assistant_text(messages: &[Message]) -> String {
    messages
        .iter()
        .rev()
        .find(|message| message.role == Role::Assistant)
        .map(|message| filter_text(&message.text_content()))
        .unwrap_or_default()
}

/// Run a complete string through [`StreamFilter`] once (push + flush) to strip
/// leaked reasoning/tool meta-tags before the answer is recorded. Removing
/// text is logged, never silent: markup stripped here leaves only its
/// surrounding blank lines in the saved answer (#38).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn filter_text(s: &str) -> String {
    let mut filter = StreamFilter::new();
    let mut out = filter.push(s);
    out.push_str(&filter.flush());
    if out.len() != s.len() {
        warn!(
            answer_bytes = s.len(),
            removed_bytes = s.len().saturating_sub(out.len()),
            leak_markers = filter.had_leaked,
            "stripped reasoning or tool-call markup from the recorded answer"
        );
    }
    out
}

mod recovery;

#[cfg(test)]
mod tests;
