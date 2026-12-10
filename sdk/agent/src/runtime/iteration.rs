use opentelemetry::trace::Status;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use capabilities_core::budget::Observed;
use capabilities_core::history;
use model::{LimitSource, ToolDef};

use super::request::request_floor_tokens;
use super::run_state::{Advertised, InTurnPass, RunState};
use super::stream::StreamOutcome;
use super::turn_history::TurnHistory;
use super::{RunEvent, Runner, RUN_LOOP_NAME};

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
        // The retry after a reply that was only reasoning asks without
        // reasoning for every build of its request: the flag is taken once, so
        // a build repeated after an in-turn compaction keeps it.
        let answer_without_reasoning = std::mem::take(&mut state.answer_without_reasoning);
        state.last_answer_without_reasoning = answer_without_reasoning;
        // A request too large to send may first compact the saved
        // conversation, once a turn, and be built again.
        let (request, parts) = loop {
            let gathering_stopped = state.gathering.stopped() && !state.memory.gate_is_waiting();
            match self
                .build_iteration_request(
                    deps,
                    state.iteration,
                    &state.total_usage,
                    &state.run_id,
                    history,
                    tool_defs,
                    tool_defs_tokens,
                    &mut state.memory,
                    &mut state.next_tool_choice,
                    answer_without_reasoning,
                    gathering_stopped,
                    &state.request_count,
                    state.in_turn_pass,
                    tx,
                )
                .await
            {
                Ok(built) => break built,
                Err(abort) if abort.compact_first => {
                    self.compact_in_turn(deps, state, history, tx).await;
                }
                Err(abort) => return IterationOutcome::Aborted(abort.history_event),
            }
        };
        state.last_tool_choice = request.tool_choice;
        // What the model is answering can call these, and no others: a list
        // of tools in a message to it names them.
        state.advertised = Advertised::of_request(&request.tools, tool_defs);
        // What was sent, estimated the way the next request will be, so the
        // reported size can correct the estimate.
        // Split as the meter names its parts, which add up to it.
        let split = crate::ContextSplit::of_request(&request.messages, &request.tools);
        let sent = split.total();
        let floor = request_floor_tokens(&request.messages, &request.tools);

        // Every engine's thinking is watched; what ends it past a limit, and
        // how the re-ask differs from the request that was stopped, is
        // `thinking_guard`'s.
        let (think_limit, recovery) = thinking_guard(
            request.reasoning.as_ref(),
            self.model.engine_profile().thinking.has_off_switch(),
            &capabilities_core::budget::effective_plan(self.model.as_ref()),
            request.max_tokens,
        );
        state.last_thinking_recovery = recovery;
        // What it was sent, against what the session sent last: the request
        // built after an in-turn compaction is the one sent, so the build it
        // replaced is never recorded.
        let what_sent = state
            .last_sent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent(&parts, &request);
        // The request's own boundary, beside its `gen_ai.call` span: one
        // request per iteration, so it takes the iteration's number.
        let _ = tx
            .send(RunEvent::RequestStart {
                n: state.iteration,
                model: self.model.name().to_string(),
                sent: std::sync::Arc::new(what_sent),
            })
            .await;
        // How long the stream may be silent: the model's setting, the first
        // output's allowance growing with what the engine has to read.
        let budget = super::stream_watch::StreamBudget::of(
            &self.model.settings(),
            state.request_count.count(self.model.name(), sent),
        );
        let mut stream = self
            .consume_stream(
                request,
                think_limit,
                budget,
                &state.continued_text,
                &span,
                tx,
            )
            .await;
        // What a broken stream held is read before anything is restored: the
        // trace keeps the evidence of a stream the run goes on to read as an
        // answer.
        let broke = super::StreamBreak::of(
            &stream.result,
            &stream.tc_order,
            &stream.tc_starts,
            &stream.tc_args,
        )
        .or_else(|| stream.held_cut());
        // The server took quoted text for a call (`quoted_call`): its text is
        // the answer, the calls it delivered put back in it, and the request
        // ended well, as the rest of this method and the run loop read it.
        let salvaged = self.took_text_for_a_call(&stream, state);
        // Tags in the text are a quote only where the run put a call back: a
        // reply the server delivered no call for is judged as any other.
        state.call_text_restored = salvaged && !stream.tc_order.is_empty();
        if salvaged {
            tracing::warn!(
                run_id = %state.run_id,
                step = state.iteration,
                calls = stream.tc_order.len(),
                code = broke.as_ref().and_then(|held| held.code.as_deref()),
                "the server took quoted text for a tool call; keeping the reply as the answer"
            );
            stream.restore_quoted_calls();
        }
        state.record_usage(&stream.usage_delta);
        // The model answered the request: what it carried of a revert has been
        // told. A stream that failed, was cancelled or was cut to ask again
        // leaves the note for the next request.
        if stream.result.is_ok() && !stream.stopped() {
            if let Some(ctx) =
                self.hook_ctx(deps, state.iteration, &state.total_usage, &state.run_id)
            {
                crate::revert_note::delivered(&ctx.session_state);
            }
        }
        // What the server reported of the request, and only that: the
        // estimate folded below is not a report and must not teach the ratio.
        let reported = stream.usage_delta.input_tokens;
        if matches!(
            stream.result,
            Err(crate::AgentError::Model(
                model::ModelError::ServerOutOfMemory { .. }
            ))
        ) {
            let count = |estimate| state.request_count.count(self.model.name(), estimate);
            self.learn_memory_limit(count(sent), count(floor));
        } else {
            let held = self
                .count_request(state, history, split, reported, tx)
                .await;
            if let (Some(held), true) = (held, stream.result.is_ok()) {
                self.forget_memory_limit_below(held);
            }
        }
        // A stream the run cut before anything reported its input (Chat
        // Completions reports usage at the end) still spent it: the turn's
        // usage takes the corrected estimate of what was sent.
        let mut usage = stream.usage_delta.clone();
        if stream.cut_without_input() {
            let estimate = state.request_count.count(self.model.name(), sent);
            let input_tokens = u32::try_from(estimate).unwrap_or(u32::MAX);
            usage.input_tokens = input_tokens;
            state.record_usage(&model::Usage {
                input_tokens,
                ..model::Usage::default()
            });
        }
        let ending = if stream.result.is_err() {
            super::RequestEnding::Failed
        } else if stream.stopped() {
            super::RequestEnding::Stopped
        } else {
            super::RequestEnding::Answered
        };
        let _ = tx
            .send(RunEvent::RequestEnd {
                n: state.iteration,
                ending,
                usage,
                // Only a stream's closing frame reports the cache; the
                // fallback and the estimate know nothing of it.
                cache_reported: stream.saw_done,
                usage_reported: stream.usage_reported,
                first_token_ms: stream
                    .first_token
                    .map(|took| u64::try_from(took.as_millis()).unwrap_or(u64::MAX)),
                stop: stream.last_stop.clone(),
                broke,
            })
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

/// What the run did when it stopped a stream for its thinking, as the stop's
/// event names it. [`thinking_guard`] picks between the first two; the others
/// are what a stop turns into where the run has to go on another way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThinkingRecovery {
    /// The next request asks again with reasoning off: the engine can turn
    /// its thinking off and the request had it on.
    ReasoningOff,
    /// The next request is the same one, with a note that the thinking was
    /// stopped: there is nothing to turn off, so the model is told to act
    /// or answer. Stopped twice running, the turn ends incomplete.
    Told,
    /// This was the second told stop in a row: nothing is asked again, and the
    /// turn ends incomplete.
    Ended,
    /// The request goes again as it was, with no note: the turn is asking the
    /// model for its final report, which says what to do, and the report's own
    /// request limit bounds the stops.
    Again,
}

/// The thinking, in tokens, a stream may spend before the run stops it (D8 of
/// epic #218): the plan's `allowance`. Only a request that asks the model to
/// reason has one; no allowance means no limit. Where the engine itself caps
/// the thinking (`Capped`), the client's count is a backstop for an engine
/// that ignores the cap, and it counts bytes, not tokens: it waits half as
/// long again, so a stream the engine kept to its cap is not cut by a count
/// that ran high.
fn thinking_limit(reasoning: Option<&model::Reasoning>, allowance: usize) -> Option<usize> {
    match reasoning? {
        model::Reasoning::Capped { tokens: cap, .. } => Some(cap.saturating_add(cap / 2)),
        reasoning if reasoning.is_on() => Some(allowance),
        _ => None,
    }
    .filter(|limit| *limit > 0)
}

/// What stops a stream's thinking, and how the run goes on after: the limit
/// in tokens (`None` for no length limit; the repeat watch is armed whatever
/// it is) and the recovery ([`ThinkingRecovery::ReasoningOff`] or
/// [`ThinkingRecovery::Told`]).
///
/// An engine whose thinking can be turned off, asked to reason, is cut at
/// [`thinking_limit`] (the plan's allowance, or half as long again as its
/// cap) and asked again with reasoning off; where that has no limit the
/// backstop below stands. Any other request (no off switch, or one that does
/// not reason, so that a re-ask would be the same request) is cut at the
/// backstop, and the model is told, not re-asked differently.
///
/// The backstop is the request's own `max_tokens`: only an engine that runs
/// past its own length limit, thinking and answer together, is cut by it,
/// which is the case that would otherwise end in nothing said. It is not
/// the thinking room `max_tokens` leaves beyond the answer's: late in a turn
/// `max_tokens` shrinks to little more than that, and a healthy thought that
/// fits (with a short call after it) must not be cut. A `Capped` request has
/// half as long again as its cap if that is more, as [`thinking_limit`]
/// allows it, since the count is of bytes, not tokens. A request with no
/// `max_tokens` has no length limit. What stops a thought before the backstop
/// is the repeat watch.
pub(super) fn thinking_guard(
    reasoning: Option<&model::Reasoning>,
    off_switch: bool,
    plan: &capabilities_core::budget::WindowPlan,
    max_tokens: Option<u32>,
) -> (Option<usize>, ThinkingRecovery) {
    let slack = match reasoning {
        Some(model::Reasoning::Capped { tokens: cap, .. }) => Some(cap.saturating_add(cap / 2)),
        _ => None,
    };
    let backstop = max_tokens
        .map(|max| max as usize)
        .into_iter()
        .chain(slack)
        .max()
        .filter(|limit| *limit > 0);
    if off_switch && reasoning.is_some_and(model::Reasoning::is_on) {
        (
            thinking_limit(reasoning, plan.reasoning_allowance).or(backstop),
            ThinkingRecovery::ReasoningOff,
        )
    } else {
        (backstop, ThinkingRecovery::Told)
    }
}

/// Why the run stopped a stream while the model was thinking: both are
/// recovered the same way ([`Runner::cut_thinking`], or
/// [`Runner::tell_thinking_stopped`] where [`thinking_guard`] says so) and
/// named apart.
#[derive(Debug, Clone, Copy)]
pub(super) enum ThinkingStop {
    /// The thinking passed the request's limit after `thought` tokens.
    PastLimit { thought: usize, limit: usize },
    /// The thinking began to repeat itself after `thought` tokens, `looped`
    /// of them the block coming round.
    Repeated { thought: usize, looped: usize },
}

impl ThinkingStop {
    /// What the model is told when its thinking was stopped and the same
    /// request goes again ([`crate::NudgeKind::ThinkingStopped`]). `kept`:
    /// the stopped reply continues one cut at the length limit, whose text
    /// stands, so the note says that of the thinking only.
    fn note(self, kept: bool) -> String {
        let why = match self {
            Self::Repeated { .. } => "its thinking repeated the same passage over and over".into(),
            Self::PastLimit { thought, .. } => {
                format!("it thought for about {thought} tokens without a tool call or an answer")
            }
        };
        if kept {
            format!(
                "Your last reply was stopped: {why}, and none of that thinking was kept. What \
                 you wrote before it stands. Do not go over it again. Make the next tool call \
                 now, or finish your answer."
            )
        } else {
            format!(
                "Your last reply was stopped: {why}, and none of it was kept. Do not go over it \
                 again. Make the next tool call now, or give your answer."
            )
        }
    }
}

impl<D, O> Runner<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    /// A stream was stopped while the model was thinking (`stop` says why) on
    /// a request whose re-ask can differ: the next request of this step asks
    /// again without reasoning, for the same kind of reply. The text it
    /// streamed first (`drafted`) is marked a draft, as a broken stream's is;
    /// a call it had begun never ran. The stop is named once, with the limit
    /// that was applied or the size of the loop.
    pub(super) async fn cut_thinking(
        &self,
        state: &mut RunState,
        step: u32,
        stop: ThinkingStop,
        drafted: &str,
        tx: &mpsc::Sender<RunEvent<O>>,
    ) {
        state.answer_without_reasoning = true;
        state.next_tool_choice = state.last_tool_choice;
        self.name_thinking_stop(
            state,
            step,
            stop,
            ThinkingRecovery::ReasoningOff,
            drafted,
            tx,
        )
        .await;
    }

    /// A stream was stopped while the model was thinking on a request that a
    /// re-ask would not change (the engine's thinking has no off switch, or
    /// the request already had it off): the same request goes again, with a
    /// note that its thinking was stopped and none of it kept
    /// ([`crate::NudgeKind::ThinkingStopped`]). Nothing of the half-reply is
    /// recorded; an assistant message that says so stands where it was, so
    /// that the note is not a second user message in a row. A second stop in
    /// a row ends the turn incomplete, with the results of the calls that ran
    /// kept; `true` when it did. While the turn is asked for its final report
    /// nothing is counted and nothing is added: the request goes again as it
    /// was, and the report's own request limit bounds it.
    pub(super) async fn tell_thinking_stopped(
        &self,
        state: &mut RunState,
        history: &mut TurnHistory,
        step: u32,
        stop: ThinkingStop,
        drafted: &str,
        tx: &mpsc::Sender<RunEvent<O>>,
    ) -> bool {
        // The request that was stopped goes again as it was.
        state.next_tool_choice = state.last_tool_choice;
        state.answer_without_reasoning = state.last_answer_without_reasoning;
        if state.reporting.is_some() {
            self.name_thinking_stop(state, step, stop, ThinkingRecovery::Again, drafted, tx)
                .await;
            return false;
        }
        let reason = state
            .budgets
            .count_cut(super::incomplete::IncompleteReason::ThinkingStopped);
        if state.budgets.cuts_in_a_row >= super::CUT_REPLY_LIMIT {
            self.name_thinking_stop(state, step, stop, ThinkingRecovery::Ended, drafted, tx)
                .await;
            let ending = super::TurnIncomplete {
                reason,
                promised: String::new(),
                recovery_spent: state.recovering,
            };
            state.terminal_history_event =
                Some((history::HistoryKind::TurnIncomplete, ending.summary()));
            self.end_incomplete(tx, &state.total_usage, &state.run_id, ending)
                .await;
            return true;
        }
        self.name_thinking_stop(state, step, stop, ThinkingRecovery::Told, drafted, tx)
            .await;
        history.push(model::Message::assistant_text(model::NO_OUTPUT));
        super::finish::nudge(
            tx,
            history,
            crate::NudgeKind::ThinkingStopped,
            stop.note(!state.continued_text.is_empty()),
        )
        .await;
        false
    }

    /// Log a thinking stop, mark the text the stream showed first a draft,
    /// and send the event that names it.
    async fn name_thinking_stop(
        &self,
        state: &RunState,
        step: u32,
        stop: ThinkingStop,
        recovery: ThinkingRecovery,
        drafted: &str,
        tx: &mpsc::Sender<RunEvent<O>>,
    ) {
        let then = match recovery {
            ThinkingRecovery::ReasoningOff => "asking again without reasoning",
            ThinkingRecovery::Told => "asking again with a note",
            ThinkingRecovery::Ended => "ending the turn",
            ThinkingRecovery::Again => "asking again",
        };
        match stop {
            ThinkingStop::PastLimit { thought, limit } => tracing::warn!(
                run_id = %state.run_id,
                step,
                thought,
                limit,
                "the model thought past its limit; {then}"
            ),
            ThinkingStop::Repeated { thought, looped } => tracing::warn!(
                run_id = %state.run_id,
                step,
                thought,
                looped,
                "the model's thinking repeated itself; {then}"
            ),
        }
        if !drafted.trim().is_empty() {
            let _ = tx
                .send(RunEvent::FinishRejected {
                    capability: RUN_LOOP_NAME.to_string(),
                    reason: "the reply was stopped while the model was still thinking".to_string(),
                    // This stream's text only: an earlier part of the reply
                    // (continued after the length limit) is kept.
                    draft_bytes: Some(drafted.len()),
                })
                .await;
        }
        let event = match stop {
            ThinkingStop::PastLimit { thought, limit } => RunEvent::ThinkingCut {
                thought,
                limit,
                recovery,
            },
            ThinkingStop::Repeated { thought, looped } => RunEvent::ThinkingRepeat {
                thought,
                looped,
                recovery,
            },
        };
        let _ = tx.send(event).await;
    }

    /// Compact the saved conversation inside the turn, once a turn (see
    /// `in_turn_compaction`): the notice, the pass, and its result. `true`
    /// when the conversation was compacted. Spends the turn's one pass
    /// whether or not it helped.
    pub(super) async fn compact_in_turn(
        &self,
        deps: &D,
        state: &mut RunState,
        history: &mut TurnHistory,
        tx: &mpsc::Sender<RunEvent<O>>,
    ) -> bool {
        state.in_turn_pass = InTurnPass::Spent;
        let ctx = self.hook_ctx(deps, state.iteration, &state.total_usage, &state.run_id);
        let pass = match ctx {
            Some(ctx) => {
                super::in_turn_compaction::prepare(&ctx, self.model.clone(), history).await
            }
            None => None,
        };
        let Some(pass) = pass else {
            return false;
        };
        // The summary takes a model call: say so before it.
        let _ = tx.send(RunEvent::Compacting).await;
        state.in_turn_pass = InTurnPass::Failed;
        let Some((before, after, summary)) = pass.run(history).await else {
            return false;
        };
        state.in_turn_pass = InTurnPass::Compacted;
        let _ = tx
            .send(RunEvent::Compacted {
                before,
                after,
                summary,
            })
            .await;
        true
    }

    /// Learn the size of the request a response just answered and report it.
    /// Returns the size the server itself reported reading, when it did and
    /// read it whole (`None` for an unreported size or a cut).
    /// A silent cut (the server read far less than was sent) is named once a
    /// run, and every stale tool-result body is shed so the next request fits
    /// what the server will really read (`docs/design/engines.md`, "Silent
    /// truncation").
    async fn count_request(
        &self,
        state: &mut RunState,
        history: &mut TurnHistory,
        split: crate::ContextSplit,
        reported: u32,
        tx: &mpsc::Sender<RunEvent<O>>,
    ) -> Option<usize> {
        let sent = split.total();
        let model = self.model.name();
        let window = capabilities_core::budget::effective_window(self.model.as_ref());
        let (tokens, held) = match state.request_count.observe(model, sent, reported) {
            Observed::Counted { tokens } => {
                // The server serves more than lulu thought: the session
                // reads the limits again after the turn.
                if window > 0 && tokens > window {
                    state.request_count.note_beyond_window(model);
                }
                (tokens, Some(tokens))
            }
            Observed::Unreported => (state.request_count.count(model, sent), None),
            Observed::Cut { expected, reported } => {
                tracing::warn!(
                    expected,
                    reported,
                    "the server read far less of the request than was sent; shedding old tool output"
                );
                // The stubs invite a re-run, once: the guards forget each call
                // the first time its result is shed.
                history.shed_tail_tool_results(0, &mut |shed| state.memory.on_shed(shed));
                if !state.prompt_cut_named {
                    state.prompt_cut_named = true;
                    let _ = tx.send(RunEvent::PromptCut { expected, reported }).await;
                }
                (expected, None)
            }
        };
        let _ = tx
            .send(RunEvent::RequestCounted {
                tokens,
                window,
                split: split.scaled_to(tokens),
            })
            .await;
        held
    }

    /// The server refused a request of `refused` tokens for memory: keep the
    /// next ones a margin under it, below any limit learned before. A limit
    /// at or under the smallest the request could become (`floor`,
    /// [`request_floor_tokens`]) could never be kept, and a refusal that
    /// small is the server short of memory for the model, not for the
    /// conversation: nothing is learned, and a limit learned before goes,
    /// since a request under it was just refused.
    fn learn_memory_limit(&self, refused: usize, floor: usize) {
        let learned = refused - refused / MEMORY_MARGIN_DIVISOR;
        if learned <= floor {
            tracing::warn!(
                refused,
                floor,
                "the server ran out of memory on a request near the smallest it can be; no limit learned"
            );
            self.model.memory_limit(None);
            return;
        }
        let limit = self
            .model
            .limits()
            .input
            .filter(|input| input.source == LimitSource::Memory)
            .map_or(learned, |input| input.tokens.min(learned));
        tracing::warn!(
            refused,
            limit,
            "the server ran out of memory; keeping requests under a learned limit"
        );
        self.model.memory_limit(Some(limit));
    }

    /// The server read a request of `tokens` whole and answered it: a limit
    /// learned from a refusal for memory goes once a request larger than the
    /// refused one (the limit plus its margin) succeeds, so the machine had
    /// room after all. Compared with the server's own count, never lulu's
    /// estimate, whose correction may have changed since the refusal.
    fn forget_memory_limit_below(&self, tokens: usize) {
        let learned = self
            .model
            .limits()
            .input
            .filter(|input| input.source == LimitSource::Memory);
        let refused = |limit: usize| limit + limit / (MEMORY_MARGIN_DIVISOR - 1);
        if learned.is_some_and(|input| tokens > refused(input.tokens)) {
            tracing::info!(
                tokens,
                "a request larger than the learned memory limit succeeded; forgetting it"
            );
            self.model.memory_limit(None);
        }
    }
}

/// The learned limit sits this fraction (one in ten) under the refused size:
/// the next request must fit, not just touch the edge again.
const MEMORY_MARGIN_DIVISOR: usize = 10;

#[cfg(test)]
mod tests {
    use model::Reasoning;

    use super::thinking_limit;

    /// Which requests have a thinking limit, and what it is.
    #[test]
    fn only_a_request_that_reasons_has_a_limit() {
        let effort = Reasoning::Effort("high".into());
        assert_eq!(thinking_limit(Some(&effort), 2_000), Some(2_000));
        assert_eq!(thinking_limit(Some(&Reasoning::Off), 2_000), None);
        assert_eq!(thinking_limit(None, 2_000), None);
        // No allowance, no limit.
        assert_eq!(thinking_limit(Some(&effort), 0), None);
        // An engine that caps the thinking itself is given half as long again.
        assert_eq!(
            thinking_limit(Some(&Reasoning::capped(2_000)), 2_000),
            Some(3_000)
        );
        assert_eq!(thinking_limit(Some(&Reasoning::capped(0)), 2_000), None);
    }
}
