use std::ops::ControlFlow;

use capabilities_core::RecoverPoisonedLock;
use opentelemetry::trace::Status;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use capabilities_core::budget::Observed;
use model::LimitSource;

use crate::run::close::LoopNext;
use crate::run::open::open_run::OpenRun;
use crate::run::reply::quoted_call::took_text_for_a_call;
use crate::run::reply::Reply;
use crate::run::request::in_turn_compaction::compact_in_turn;
use crate::run::request::request_cycle::{build_iteration_request, RequestBuildAbort};
use crate::run::request::request_floor_tokens;
use crate::run::request::sent_parts::Parts;
use crate::run::state::Advertised;
use crate::run::stream::thinking_stop::{thinking_guard, thinking_repeat_recovery, ThinkingFacts};
use crate::run::stream::{consume_stream, StreamAsk, StreamOutcome};
use crate::run::{Deps, RunEvent, RunnerCore, StreamBreak};

/// Ask for this iteration's reply: build and send the request and read its
/// stream (see [`process_iteration`] and [`consume_stream`]).
pub(super) async fn request_reply<D: Deps>(
    run: &mut OpenRun<'_, D>,
) -> ControlFlow<LoopNext, Reply> {
    let (span, stream) = match process_iteration(run).await {
        ControlFlow::Continue((span, stream)) => (span, *stream),
        ControlFlow::Break(next) => return ControlFlow::Break(next),
    };
    let StreamOutcome {
        result,
        text_buf,
        think_blocks,
        calls,
        last_stop,
        stop,
        ..
    } = stream;
    ControlFlow::Continue(Reply {
        span,
        result,
        text: text_buf,
        thinking: think_blocks,
        calls,
        last_stop,
        stop,
        cut_ending: None,
    })
}

/// Build and consume one model iteration, including its telemetry span and
/// run-level usage accounting: the iteration's span and what its stream
/// held, or the end of the run when no request could be built. Terminal
/// policy and tool dispatch are later stages of the iteration.
pub(super) async fn process_iteration<D: Deps>(
    run: &mut OpenRun<'_, D>,
) -> ControlFlow<LoopNext, (tracing::Span, Box<StreamOutcome>)> {
    let span = tracing::info_span!(
        "agent.iteration",
        iteration.n = run.state.iteration,
        history.messages = run.history.len(),
        mlflow.spanType = "AGENT",
    );
    let (request, parts) = build_request(run).await?;
    // What was sent, estimated the way the next request will be, so the
    // reported size can correct the estimate.
    // Split as the meter names its parts, which add up to it.
    let size = SentSize {
        split: crate::ContextSplit::of_request(&request.messages, &request.tools),
        floor: request_floor_tokens(&request.messages, &request.tools),
    };
    let (stream, broke) = read_reply(run, request, &parts, size.split.total(), &span).await;
    account_reply(run, &stream, size, broke).await;
    if let Err(error) = &stream.result {
        span.set_status(Status::error(error.to_string()));
    }
    ControlFlow::Continue((span, Box::new(stream)))
}

/// The size of the request sent, as estimated before it went: its parts as
/// the meter names them, and the smallest it could become.
struct SentSize {
    split: crate::ContextSplit,
    floor: usize,
}

/// Build this iteration's request, compacting the saved conversation first
/// where it is too large to send, and note the tool choice and the tools it
/// offers; or the end of the run when no request could be built.
async fn build_request<D: Deps>(
    run: &mut OpenRun<'_, D>,
) -> ControlFlow<LoopNext, (model::CompletionRequest, Parts)> {
    let runner = run.runner;
    // The retry after a reply that was only reasoning asks without
    // reasoning for every build of its request, and the retry after a
    // loop-guard stop one level down: the ceiling is taken once, so a
    // build repeated after an in-turn compaction keeps it. What the turn
    // has lowered for good (`thinking_ceiling`) holds beside it.
    let once = std::mem::take(&mut run.state.request.once_ceiling);
    run.state.request.last_once_ceiling = once;
    let ceiling = once.lower_of(
        run.state.request.thinking_ceiling,
        runner
            .effort
            .as_ref()
            .map_or(&[][..], |effort| effort.values.as_slice()),
    );
    // A request too large to send may first compact the saved
    // conversation, once a turn, and be built again.
    let (request, parts) = loop {
        let gathering_stopped =
            run.state.gathering.stopped() && !run.state.seen_calls.gate_is_waiting();
        match build_iteration_request(run, ceiling, gathering_stopped).await {
            Ok(built) => break built,
            Err(RequestBuildAbort::CompactFirst) => {
                compact_in_turn(run).await;
            }
            Err(RequestBuildAbort::Failed(ending)) => {
                return ControlFlow::Break(LoopNext::End(ending));
            }
        }
    };
    run.state.request.last_tool_choice = request.tool_choice;
    // What the model is answering can call these, and no others: a list
    // of tools in a message to it names them.
    run.state.advertised = Advertised::of_request(&request.tools, &run.tools.defs);
    ControlFlow::Continue((request, parts))
}

/// Send the request and read its stream: the thinking limit, the
/// `RequestStart` event, the stream itself, what broke it and the calls a
/// server took as quoted text. `sent` is the request's estimated size.
async fn read_reply<D: Deps>(
    run: &mut OpenRun<'_, D>,
    request: model::CompletionRequest,
    parts: &Parts,
    sent: usize,
    span: &tracing::Span,
) -> (StreamOutcome, Option<StreamBreak>) {
    let runner = run.runner;
    // Every engine's thinking is watched; what ends it past a limit, and
    // what the run does after, is `thinking_guard`'s. What the engine does
    // with the request's level is the model's own fact (`effort_step`), so
    // no engine is named here.
    let step = request
        .reasoning
        .as_ref()
        .and_then(model::Reasoning::effort)
        .and_then(|level| runner.model.effort_step(level));
    let facts = ThinkingFacts {
        off_switch: runner.model.engine_profile().thinking.has_off_switch(),
        step,
    };
    let (think_limit, recovery) = thinking_guard(
        request.reasoning.as_ref(),
        facts,
        &capabilities_core::budget::effective_plan(runner.model.as_ref()),
        request.max_tokens,
    );
    run.state.request.last_thinking_recovery = recovery;
    run.state.request.last_repeat_recovery =
        thinking_repeat_recovery(request.reasoning.as_ref(), facts);
    // What it was sent, against what the session sent last: the request
    // built after an in-turn compaction is the one sent, so the build it
    // replaced is never recorded.
    let what_sent = run
        .state
        .sent
        .last_sent
        .lock()
        .recover_poisoned()
        .sent(parts, &request);
    // The request's own boundary, beside its `gen_ai.call` span: one
    // request per iteration, so it takes the iteration's number.
    run.events
        .send(RunEvent::RequestStart {
            n: run.state.iteration,
            model: runner.model.name().to_string(),
            sent: std::sync::Arc::new(what_sent),
        })
        .await;
    // How long the stream may be silent: the model's setting, the first
    // output's allowance growing with what the engine has to read.
    let budget = crate::run::stream::stream_watch::StreamBudget::of(
        &runner.model.settings(),
        run.state
            .sent
            .request_count
            .count(runner.model.name(), sent),
    );
    let mut stream = consume_stream(
        runner,
        StreamAsk {
            request,
            think_limit,
            budget,
            prior: &run.state.carried.continued_text,
        },
        span,
        &run.events,
    )
    .await;
    // What a broken stream held is read before anything is restored: the
    // trace keeps the evidence of a stream the run goes on to read as an
    // answer.
    let broke = StreamBreak::of(&stream.result, &stream.calls)
        .or_else(|| crate::run::stream::cut_reply::held_cut(&stream));
    // The server took quoted text for a call (`quoted_call`): its text is
    // the answer, the calls it delivered put back in it, and the request
    // ended well, as the rest of this method and the run loop read it.
    let salvaged = took_text_for_a_call(run, &stream);
    // Tags in the text are a quote only where the run put a call back: a
    // reply the server delivered no call for is judged as any other.
    run.state.carried.call_text_restored = salvaged && !stream.calls.is_empty();
    if salvaged {
        tracing::warn!(
            run_id = %run.state.run_id,
            step = run.state.iteration,
            calls = stream.calls.len(),
            code = broke.as_ref().and_then(|held| held.code.as_deref()),
            "the server took quoted text for a tool call; keeping the reply as the answer"
        );
        crate::run::reply::quoted_call::restore_quoted_calls(&mut stream);
    }
    (stream, broke)
}

/// Account for what the request spent: the run's usage, the revert note
/// delivered, the request count and the RAM limit, and the `RequestEnd`
/// event.
async fn account_reply<D: Deps>(
    run: &mut OpenRun<'_, D>,
    stream: &StreamOutcome,
    size: SentSize,
    broke: Option<StreamBreak>,
) {
    let runner = run.runner;
    let sent = size.split.total();
    run.state.record_usage(&stream.usage_delta);
    // The model answered the request: what it carried of a revert has been
    // told. A stream that failed, was cancelled or was cut to ask again
    // leaves the note for the next request.
    if stream.result.is_ok() && !stream.stopped() {
        if let Some(ctx) = run.hook_ctx() {
            crate::conversation::revert_note::delivered(&ctx.session.state);
        }
    }
    // What the server reported of the request, and only that: the
    // estimate folded below is not a report and must not teach the ratio.
    let reported = stream.usage_delta.input_tokens;
    if matches!(
        stream.result,
        Err(crate::RunError::Model(
            model::ModelError::ServerOutOfMemory { .. }
        ))
    ) {
        let count = |estimate| {
            run.state
                .sent
                .request_count
                .count(runner.model.name(), estimate)
        };
        learn_ram_limit(runner, count(sent), count(size.floor));
    } else {
        let held = count_request(run, size.split, reported).await;
        if let (Some(held), true) = (held, stream.result.is_ok()) {
            forget_memory_limit_below(runner, held);
        }
    }
    // A stream the run cut before anything reported its input (Chat
    // Completions reports usage at the end) still spent it: the turn's
    // usage takes the corrected estimate of what was sent.
    let mut usage = stream.usage_delta.clone();
    if stream.cut_without_input() {
        let estimate = run
            .state
            .sent
            .request_count
            .count(runner.model.name(), sent);
        let input_tokens = u32::try_from(estimate).unwrap_or(u32::MAX);
        usage.input_tokens = input_tokens;
        run.state.record_usage(&model::Usage {
            input_tokens,
            ..model::Usage::default()
        });
    }
    let ending = if stream.result.is_err() {
        crate::run::RequestEnding::Failed
    } else if stream.stopped() {
        crate::run::RequestEnding::Stopped
    } else {
        crate::run::RequestEnding::Answered
    };
    run.events
        .send(RunEvent::RequestEnd {
            n: run.state.iteration,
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
            watch: stream.watch.clone(),
        })
        .await;
}

/// Learn the size of the request a response just answered and report it.
/// Returns the size the server itself reported reading, when it did and
/// read it whole (`None` for an unreported size or a cut).
/// A silent cut (the server read far less than was sent) is named once a
/// run, and every stale tool-result body is shed so the next request fits
/// what the server will really read (`docs/design/engines.md`, "Silent
/// truncation").
async fn count_request<D: Deps>(
    run: &mut OpenRun<'_, D>,
    split: crate::ContextSplit,
    reported: u32,
) -> Option<usize> {
    let sent = split.total();
    let model = run.runner.model.name();
    let window = capabilities_core::budget::effective_window(run.runner.model.as_ref());
    let state = &mut run.state;
    let (tokens, held) = match state.sent.request_count.observe(model, sent, reported) {
        Observed::Counted { tokens } => {
            // The server serves more than lulu thought: the session
            // reads the limits again after the turn.
            if window > 0 && tokens > window {
                state.sent.request_count.note_beyond_window(model);
            }
            (tokens, Some(tokens))
        }
        Observed::Unreported => (state.sent.request_count.count(model, sent), None),
        Observed::Cut { expected, reported } => {
            tracing::warn!(
                expected,
                reported,
                "the server read far less of the request than was sent; shedding old tool output"
            );
            // The stubs invite a re-run, once: the guards forget each call
            // the first time its result is shed.
            run.history
                .shed_tail_tool_results(0, &mut |shed| state.seen_calls.on_shed(shed));
            if !state.sent.prompt_cut_named {
                state.sent.prompt_cut_named = true;
                run.events
                    .send(RunEvent::PromptCut { expected, reported })
                    .await;
            }
            (expected, None)
        }
    };
    run.events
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
fn learn_ram_limit<D: Deps>(runner: &RunnerCore<D>, refused: usize, floor: usize) {
    let learned = refused - refused / MEMORY_MARGIN_DIVISOR;
    if learned <= floor {
        tracing::warn!(
            refused,
            floor,
            "the server ran out of memory on a request near the smallest it can be; no limit learned"
        );
        runner.model.memory_limit(None);
        return;
    }
    let limit = runner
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
    runner.model.memory_limit(Some(limit));
}

/// The server read a request of `tokens` whole and answered it: a limit
/// learned from a refusal for memory goes once a request larger than the
/// refused one (the limit plus its margin) succeeds, so the machine had
/// room after all. Compared with the server's own count, never lulu's
/// estimate, whose correction may have changed since the refusal.
fn forget_memory_limit_below<D: Deps>(runner: &RunnerCore<D>, tokens: usize) {
    let learned = runner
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
        runner.model.memory_limit(None);
    }
}

/// The learned limit sits this fraction (one in ten) under the refused size:
/// the next request must fit, not just touch the edge again.
const MEMORY_MARGIN_DIVISOR: usize = 10;
