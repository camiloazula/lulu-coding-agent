use opentelemetry::trace::Status;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use capabilities_core::budget::Observed;
use capabilities_core::history;
use model::ToolDef;

use super::request::post_hook_request_tokens;
use super::run_state::RunState;
use super::stream::StreamOutcome;
use super::turn_history::TurnHistory;
use super::{RunEvent, Runner};

pub(super) enum IterationOutcome {
    Aborted(Option<(history::HistoryKind, String)>),
    Completed {
        span: tracing::Span,
        stream: Box<StreamOutcome>,
    },
}

impl<D, O> Runner<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    /// Build and consume one model iteration, including its telemetry span and
    /// run-level usage accounting. Terminal policy and tool dispatch remain in
    /// the outer loop.
    #[allow(
        clippy::too_many_arguments,
        reason = "iteration processing receives the explicit immutable run policy"
    )]
    pub(super) async fn process_iteration(
        &self,
        deps: &D,
        state: &mut RunState,
        history: &mut TurnHistory,
        tool_defs: &[ToolDef],
        tool_defs_tokens: usize,
        tx: &mpsc::Sender<RunEvent<O>>,
    ) -> IterationOutcome {
        let span = tracing::info_span!(
            "agent.iteration",
            iteration.n = state.iteration,
            history.messages = history.len(),
            mlflow.spanType = "AGENT",
        );
        // A request too large to send may first compact the saved
        // conversation, once a turn, and be built again.
        let request = loop {
            match self
                .build_iteration_request(
                    deps,
                    state.iteration,
                    &state.total_usage,
                    &state.run_id,
                    history,
                    tool_defs,
                    tool_defs_tokens,
                    &state.work_ledger,
                    &mut state.next_tool_choice,
                    state.gathering.budget_spent(),
                    &state.request_count,
                    !state.compacted_in_turn,
                    tx,
                )
                .await
            {
                Ok(request) => break request,
                Err(abort) if abort.compact_first => {
                    state.compacted_in_turn = true;
                    let ctx =
                        self.hook_ctx(deps, state.iteration, &state.total_usage, &state.run_id);
                    if let Some(ctx) = ctx {
                        if let Some((before, after)) =
                            super::in_turn_compaction::compact(&ctx, self.model.clone(), history)
                                .await
                        {
                            let _ = tx.send(RunEvent::Compacted { before, after }).await;
                        }
                    }
                }
                Err(abort) => return IterationOutcome::Aborted(abort.history_event),
            }
        };
        state.last_tool_choice = request.tool_choice;
        // What was sent, estimated the way the next request will be, so the
        // reported size can correct the estimate.
        let sent = post_hook_request_tokens(&request.messages, &request.tools);

        let stream = self.consume_stream(request, &span, tx).await;
        state.record_usage(&stream.usage_delta);
        self.count_request(state, history, sent, stream.usage_delta.input_tokens, tx)
            .await;
        if let Err(error) = &stream.result {
            span.set_status(Status::error(error.to_string()));
        }
        IterationOutcome::Completed {
            span,
            stream: Box::new(stream),
        }
    }
}

impl<D, O> Runner<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    /// Learn the size of the request a response just answered and report it.
    /// A silent cut (the server read far less than was sent) is named once a
    /// run, and every stale tool-result body is shed so the next request fits
    /// what the server will really read (`docs/design/engines.md`, "Silent
    /// truncation").
    async fn count_request(
        &self,
        state: &mut RunState,
        history: &mut TurnHistory,
        sent: usize,
        reported: u32,
        tx: &mpsc::Sender<RunEvent<O>>,
    ) {
        let model = self.model.name();
        let window = capabilities_core::budget::effective_window(self.model.as_ref());
        let tokens = match state.request_count.observe(model, sent, reported) {
            Observed::Counted { tokens } => {
                // The server serves more than lulu thought: the session
                // reads the limits again after the turn.
                if window > 0 && tokens > window {
                    state.request_count.note_beyond_window(model);
                }
                tokens
            }
            Observed::Unreported => state.request_count.count(model, sent),
            Observed::Cut { expected, reported } => {
                tracing::warn!(
                    expected,
                    reported,
                    "the server read far less of the request than was sent; shedding old tool output"
                );
                history.shed_tail_tool_results(0);
                if !state.prompt_cut_named {
                    state.prompt_cut_named = true;
                    let _ = tx.send(RunEvent::PromptCut { expected, reported }).await;
                }
                expected
            }
        };
        let _ = tx.send(RunEvent::RequestCounted { tokens, window }).await;
    }
}
