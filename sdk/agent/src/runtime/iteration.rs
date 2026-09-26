use opentelemetry::trace::Status;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use capabilities_core::history;
use model::ToolDef;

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
        let request = match self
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
                tx,
            )
            .await
        {
            Ok(request) => request,
            Err(abort) => return IterationOutcome::Aborted(abort.history_event),
        };
        state.last_tool_choice = request.tool_choice;

        let stream = self.consume_stream(request, &span, tx).await;
        state.record_usage(&stream.usage_delta);
        if let Err(error) = &stream.result {
            span.set_status(Status::error(error.to_string()));
        }
        IterationOutcome::Completed {
            span,
            stream: Box::new(stream),
        }
    }
}
