use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;
use tracing::Instrument;

use capabilities_core::ToolIdentity;
use model::{CompletionRequest, StopReason, StreamEvent, Usage};

use super::args_repeat::ArgsRepeatWatch;
use super::cut_reply::RunCut;
use super::stream_watch::{StreamBudget, StreamWatch};
use super::{AgentError, RunEvent, Runner};

/// The accumulated state of one consumed model-completion stream, returned by
/// [`Runner::consume_stream`] so the run loop can assemble the assistant message
/// and decide how the turn ends. Holds the stream's text/thinking/tool-call
/// buffers plus the usage and stop bookkeeping the loop folds into the turn
/// total.
pub(super) struct StreamOutcome {
    /// Result of consuming the stream. `Err` propagates a model/stream error
    /// (after the loop's reactive-overflow retry check).
    pub(super) result: Result<(), AgentError>,
    /// Accumulated free-text deltas (the assistant's prose answer).
    pub(super) text_buf: String,
    /// Completed `(content, signature)` thinking blocks, in order.
    pub(super) think_blocks: Vec<(String, String)>,
    /// Tool-call accumulators: id→name, id→args, and insertion order.
    pub(super) tc_starts: std::collections::HashMap<String, String>,
    pub(super) tc_args: std::collections::HashMap<String, String>,
    pub(super) tc_order: Vec<String>,
    /// How many bytes of `text_buf` had arrived when each call in `tc_order`
    /// began (the same order): where the call sat in the text. A server that
    /// took quoted text for a call delivers it in the middle of the answer
    /// ([`Runner::took_text_for_a_call`]).
    pub(super) tc_text_at: Vec<usize>,
    /// The calls the stream ended with a `ToolCallEnd`: a call with no
    /// arguments at all is whole only if it was ended (the stream cut short
    /// is silent about it).
    pub(super) tc_ended: std::collections::HashSet<String>,
    /// Whether a terminal `Done` frame arrived; if not, the loop folds
    /// `last_stream_usage` into the turn total instead (M2).
    pub(super) saw_done: bool,
    /// The last cumulative `UsageUpdate` seen (input, output), used as the
    /// usage fallback when no `Done` frame closes the stream.
    pub(super) last_stream_usage: Option<(u32, u32)>,
    /// The server sent a count of the request's tokens (its closing frame or
    /// a mid-stream update held some). A closing frame with none, or no
    /// frame, leaves `usage_delta` as zero, or as the run's own estimate:
    /// not a count.
    pub(super) usage_reported: bool,
    /// Why this generation stopped, threaded to `before_finish`.
    pub(super) last_stop: Option<StopReason>,
    /// This iteration's token usage, to be added to the run total by the
    /// caller. Folded from `Done` (or the `UsageUpdate` fallback; a stream the
    /// run stopped for thinking too long never reaches its `Done`, and its
    /// thinking is counted at the prose rate).
    pub(super) usage_delta: Usage,
    /// The thinking tokens streamed and the limit they passed, when the
    /// stream was stopped for passing its thinking limit (see
    /// [`Runner::consume_stream`]). The reply is unfinished and is not to be
    /// recorded: the run asks again without reasoning. `None` for a stream
    /// that ended on its own.
    pub(super) thinking_cut: Option<(usize, usize)>,
    /// The thinking tokens streamed and the tokens of them that were the
    /// loop, when the stream was stopped because its thinking began to
    /// repeat itself (the `RepeatWatch` on the thinking, armed with the
    /// thinking limit). As a thinking cut, the reply is unfinished and is not
    /// to be recorded: the run asks again without reasoning. `None` for a
    /// stream whose thinking did not loop.
    pub(super) thinking_repeat: Option<(usize, usize)>,
    /// The tokens (at the prose rate) and the bytes of the reply that were
    /// dropped when the stream was stopped for repeating itself (see
    /// `RepeatWatch`). The reply is whole as it stands: `text_buf` ends where the loop began and
    /// the stop is a natural one. `None` for a stream that did not loop. A
    /// loop that began in the text a length-limit continuation carries cuts
    /// only the continuation: all of it is dropped and the carried text stays
    /// as it was (it holds the copies the rule allows before a third).
    pub(super) repeat_cut: Option<(usize, usize)>,
    /// Why the run stopped this stream while a call may have been under way:
    /// it was silent past its budget, or a call's arguments looped
    /// ([`RunCut`]). A transport that timed out waiting for bytes reads as the
    /// first. The reply is unfinished: the calls that arrived whole are kept
    /// and the rest dropped ([`super::cut_reply`]). `None` for a stream that
    /// ended on its own.
    pub(super) cut: Option<RunCut>,
    /// How long the model took to begin answering (its first text, thought
    /// or tool call), as the `gen_ai.call` span measures it; `None` when it
    /// never did.
    pub(super) first_token: Option<std::time::Duration>,
}

impl StreamOutcome {
    /// Whether the run stopped this stream (a thinking cut, a repeating
    /// thought, a repeat cut or a silent or looping call) before any frame reported the request's
    /// size. Such a stream never reached its `Done`, and a Chat Completions
    /// stream reports usage only
    /// there, so the turn's usage has none of its input: the caller adds the
    /// estimate of what was sent. A Messages stream reports the input at
    /// `message_start`, before any cut, so its `usage_delta` already holds it
    /// and this is false (the input is never counted twice).
    pub(super) fn cut_without_input(&self) -> bool {
        self.stopped() && !self.saw_done && self.usage_delta.input_tokens == 0
    }

    /// Whether the run stopped this stream itself, for any of its reasons,
    /// rather than reading it to its end.
    pub(super) fn stopped(&self) -> bool {
        self.thinking_cut.is_some()
            || self.thinking_repeat.is_some()
            || self.repeat_cut.is_some()
            || self.cut.is_some()
    }
}

impl<D, O> Runner<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    /// Consume one model-completion stream end to end, accumulating the
    /// text/thinking/tool-call buffers and the usage/stop bookkeeping into a
    /// [`StreamOutcome`]. Forwards `TextDelta`/`ThinkingDelta`/`UsageUpdate`
    /// events to the UI as they arrive. The work runs inside `iter_span` so the
    /// `gen_ai.call` child span attaches via task-context propagation. The
    /// returned `result` carries any stream error for the loop's
    /// reactive-overflow retry; usage and the final/only thinking block are
    /// already folded in here.
    ///
    /// A reply that starts repeating itself is stopped too: once the text has
    /// said a block of prose a third time, back to back (`RepeatWatch`), the
    /// stream is dropped and the text is cut back to where the loop began
    /// ([`StreamOutcome::repeat_cut`]). It is not watched once a tool call has
    /// begun. The arguments of a call that does not write a file are watched
    /// instead ([`ArgsRepeatWatch`]).
    ///
    /// The stream is also timed (`budget`, [`StreamWatch`]): one that delivers
    /// no output ([`StreamEvent::is_output`]) for longer than its budget is
    /// dropped on the spot ([`StreamOutcome::cut`]), and after
    /// [`super::QUIET_NOTICE_AFTER`] of silence once output has begun the run
    /// says so ([`RunEvent::StreamQuiet`]).
    ///
    /// `prior` is the text of the reply cut off at the length limit that this
    /// stream continues (empty otherwise): the watch reads the two as one
    /// reply, so copies that straddle the continuation are seen.
    ///
    /// With a `think_limit` (tokens), the thinking that streams is counted
    /// (at the prose rate, as it arrives); past the limit the stream is
    /// dropped on the spot and the outcome says so
    /// ([`StreamOutcome::thinking_cut`]). Whatever the half-reply held (its
    /// text, a tool call it had begun) is the caller's to discard; nothing
    /// here records anything. A `RepeatWatch` reads the thinking whatever the
    /// limit is: a thought that says a block a third time, back to back, is
    /// a loop the limit would otherwise be the only end of (the 2026-11-06
    /// session spent its whole allowance on three sentences coming round, and
    /// a thought with no limit would never end), so the stream is dropped
    /// there instead ([`StreamOutcome::thinking_repeat`]). How the run goes on
    /// is [`super::iteration::ThinkingRecovery`]'s. With no `think_limit` only
    /// the watch ends a thought.
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) async fn consume_stream(
        &self,
        req: CompletionRequest,
        think_limit: Option<usize>,
        budget: StreamBudget,
        prior: &str,
        iter_span: &tracing::Span,
        tx: &mpsc::Sender<RunEvent<O>>,
    ) -> StreamOutcome {
        use futures::StreamExt;

        let mut text_buf = String::new();
        // Extended thinking arrives as one or more blocks, each ending
        // with its own signature. Concatenating every delta into one
        // buffer and joining the signatures yields a block whose signature
        // fails to validate when replayed next turn — keep each block's
        // content paired with its signature instead (M7). `cur_*` holds the
        // block in progress; a thinking delta that arrives after the
        // current block's signature closed begins a new block.
        let mut think_blocks: Vec<(String, String)> = Vec::new();
        let mut cur_think = String::new();
        let mut cur_sig = String::new();
        let mut tc_starts: std::collections::HashMap<String, String> =
            std::collections::HashMap::new(); // id→name
        let mut tc_args: std::collections::HashMap<String, String> =
            std::collections::HashMap::new(); // id→args
        let mut tc_order: Vec<String> = Vec::new(); // insertion order
        let mut tc_text_at: Vec<usize> = Vec::new(); // where each began in the text
        let mut tc_ended: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut args_watch: std::collections::HashMap<String, ArgsRepeatWatch> =
            std::collections::HashMap::new();
        let mut cut: Option<RunCut> = None;

        // Usage bookkeeping for this iteration. Built-in providers emit a
        // terminal `Done`; the fallback below covers custom/out-of-tree
        // streams, and a stream the run stopped for thinking too long,
        // so the turn total doesn't silently lose this iteration's
        // tokens (M2).
        let mut saw_done = false;
        let mut usage_reported = false;
        let mut last_stream_usage: Option<(u32, u32)> = None;
        // Why this iteration's generation stopped. The terminal text path
        // continues a MaxTokens reply itself (and ends the turn incomplete
        // when it is cut off again); both terminal paths thread it to
        // before_finish so a validator can tell a truncated answer from a
        // natural stop.
        let mut last_stop: Option<StopReason> = None;
        let mut usage_delta = Usage::default();
        let mut thought_bytes = 0_usize;
        let mut thinking_cut: Option<(usize, usize)> = None;
        let mut repeat = super::repetition::RepeatWatch::after(prior);
        let mut repeat_cut: Option<(usize, usize)> = None;
        // The thinking is a stream of its own: its watch starts empty and
        // reads none of the text, as the text's reads none of the thinking.
        let mut repeat_think = super::repetition::RepeatWatch::default();
        let mut thinking_repeat: Option<(usize, usize)> = None;
        let mut streamed_text = 0_usize;
        let mut first_token: Option<std::time::Duration> = None;

        let result: Result<(), AgentError> = async {
            let sent = std::time::Instant::now();
            let mut watch = StreamWatch::new(budget, tokio::time::Instant::now());
            let mut stream = self.model.stream(req);
            loop {
                let next = match watch.next_wake() {
                    None => stream.next().await,
                    Some(wake) => tokio::select! {
                        next = stream.next() => next,
                        () = tokio::time::sleep_until(wake) => {
                            let now = tokio::time::Instant::now();
                            if let Some(silent) = watch.expired(now) {
                                cut = Some(silent);
                                break;
                            }
                            if let Some(quiet_ms) = watch.quiet_due(now) {
                                let _ = tx.send(RunEvent::StreamQuiet { quiet_ms: Some(quiet_ms) }).await;
                            }
                            continue;
                        }
                    },
                };
                let Some(event) = next else { break };
                let event = match event {
                    // The transport gave up waiting for bytes: the same as
                    // the watchdog's own cut (the budget is off for a model
                    // whose setting turns it off, and its error stands).
                    Err(model::ModelError::Stream {
                        kind: model::StreamErrorKind::Timeout,
                        ..
                    }) if watch.is_on() => {
                        cut = Some(RunCut::Silent {
                            waited: watch.silent_for(tokio::time::Instant::now()),
                            output_started: watch.output_started(),
                        });
                        break;
                    }
                    event => event.map_err(AgentError::Model)?,
                };
                if event.is_output() {
                    if first_token.is_none() {
                        first_token = Some(sent.elapsed());
                    }
                    if watch.output(tokio::time::Instant::now()) {
                        let _ = tx.send(RunEvent::StreamQuiet { quiet_ms: None }).await;
                    }
                }
                match event {
                    StreamEvent::TextDelta(d) => {
                        let _ = tx.send(RunEvent::TextDelta(d.clone())).await;
                        text_buf.push_str(&d);
                        streamed_text += d.len();
                        if tc_starts.is_empty() {
                            if let Some(keep) = repeat.feed(&d) {
                                // `keep` counts from the start of the reply,
                                // the text a continuation carries included;
                                // only this stream's own text is cut (a
                                // frontend holds it as a block of its own
                                // when a thought came between).
                                let keep = keep.saturating_sub(prior.len());
                                let bytes = streamed_text - keep;
                                repeat_cut =
                                    Some((bytes / model::estimate::PROSE_BYTES_PER_TOKEN, bytes));
                                text_buf.truncate(keep);
                                break;
                            }
                        }
                    }
                    StreamEvent::ThinkingDelta(d) => {
                        // A delta after the current block's signature
                        // closed signals the next thinking block — flush
                        // the completed one first so signatures stay paired.
                        if !cur_sig.is_empty() {
                            think_blocks.push((
                                std::mem::take(&mut cur_think),
                                std::mem::take(&mut cur_sig),
                            ));
                        }
                        let _ = tx.send(RunEvent::ThinkingDelta(d.clone())).await;
                        cur_think.push_str(&d);
                        thought_bytes += d.len();
                        let thought = thought_bytes / model::estimate::PROSE_BYTES_PER_TOKEN;
                        if let Some(limit) = think_limit.filter(|limit| thought > *limit) {
                            thinking_cut = Some((thought, limit));
                            break;
                        }
                        if tc_starts.is_empty() {
                            if let Some(keep) = repeat_think.feed(&d) {
                                let looped = (thought_bytes - keep.min(thought_bytes))
                                    / model::estimate::PROSE_BYTES_PER_TOKEN;
                                thinking_repeat = Some((thought, looped));
                                break;
                            }
                        }
                    }
                    StreamEvent::SignatureDelta(d) => {
                        cur_sig.push_str(&d);
                    }
                    StreamEvent::ToolCallStart { id, name } => {
                        // A provider may repeat `ToolCallStart` for the
                        // same id (e.g. the function name lands in more
                        // than one chunk). Record each id once: re-inserting
                        // would clear the args accumulated so far and push a
                        // duplicate into `tc_order`, emitting two
                        // `ToolStart`s and dispatching the call twice (M4).
                        if !tc_starts.contains_key(&id) {
                            // Shown while its arguments stream: for an edit
                            // or a write, most of the reply.
                            let verb = self.calling_verb(&name);
                            let _ = tx.send(RunEvent::ToolCalling { verb }).await;
                            // Only a call that writes no file, and whose
                            // tool the run knows by identity, is watched
                            // for a loop in its arguments.
                            let identity = ToolIdentity::parse(self.resolve_tool_name(&name));
                            if let Some(identity) = identity.filter(|tool| !tool.writes_file()) {
                                args_watch.insert(
                                    id.clone(),
                                    ArgsRepeatWatch::new(identity == ToolIdentity::Bash),
                                );
                            }
                            tc_starts.insert(id.clone(), name);
                            tc_args.insert(id.clone(), String::new());
                            tc_order.push(id);
                            tc_text_at.push(text_buf.len());
                        }
                    }
                    StreamEvent::ToolCallArgsDelta { id, fragment } => {
                        let looped = args_watch
                            .get_mut(&id)
                            .and_then(|watch| watch.feed(&fragment));
                        if let Some((copies, bytes)) = looped {
                            cut = Some(RunCut::ArgsLoop {
                                id: id.clone(),
                                copies,
                                bytes,
                            });
                        }
                        tc_args.entry(id).and_modify(|s| s.push_str(&fragment));
                        if cut.is_some() {
                            break;
                        }
                    }
                    StreamEvent::ToolCallEnd { id } => {
                        tc_ended.insert(id);
                    }
                    StreamEvent::UsageUpdate { input, output } => {
                        last_stream_usage = Some((input, output));
                        usage_reported |= input > 0 || output > 0;
                        let _ = tx.send(RunEvent::UsageUpdate { input, output }).await;
                    }
                    StreamEvent::Done { usage, stop } => {
                        usage_delta.input_tokens += usage.input_tokens;
                        usage_delta.output_tokens += usage.output_tokens;
                        usage_delta.cache_read_tokens += usage.cache_read_tokens;
                        usage_delta.cache_creation_tokens += usage.cache_creation_tokens;
                        usage_reported |= usage.input_tokens > 0 || usage.output_tokens > 0;
                        last_stop = stop;
                        saw_done = true;
                    }
                }
            }
            Ok(())
        }
        .instrument(iter_span.clone())
        .await;

        // Fallback for a stream that ends without a terminal `Done` (a custom
        // stream that closes cleanly, or one the run stopped for thinking too
        // long): fold the last cumulative `UsageUpdate` so this iteration's
        // tokens still land in the turn total (M2). The cut's input rests on it
        // when the stream reported one; otherwise the caller adds the estimate
        // ([`StreamOutcome::cut_without_input`]).
        if !saw_done {
            if let Some((input, output)) = last_stream_usage {
                usage_delta.input_tokens += input;
                usage_delta.output_tokens += output;
            }
        }

        // A stream stopped here never reached its `Done`, and what it spent
        // is real output: count the thinking and the text at the prose rate
        // when the engine reported less. (Its input is the stream's own only
        // when it reported it before the cut, as a Messages `message_start`
        // does; a Chat Completions stream reports usage at the end, so the
        // caller adds the estimate: [`StreamOutcome::cut_without_input`].)
        if (thinking_cut.is_some()
            || thinking_repeat.is_some()
            || repeat_cut.is_some()
            || cut.is_some())
            && !saw_done
        {
            let written: usize = tc_args.values().map(String::len).sum();
            let spent =
                (thought_bytes + streamed_text + written) / model::estimate::PROSE_BYTES_PER_TOKEN;
            let spent = u32::try_from(spent).unwrap_or(u32::MAX);
            usage_delta.output_tokens = usage_delta.output_tokens.max(spent);
        }

        // Close out the final (or only) thinking block.
        if !cur_think.is_empty() || !cur_sig.is_empty() {
            think_blocks.push((cur_think, cur_sig));
        }

        StreamOutcome {
            result,
            text_buf,
            think_blocks,
            tc_starts,
            tc_args,
            tc_order,
            tc_text_at,
            tc_ended,
            saw_done,
            last_stream_usage,
            usage_reported,
            last_stop,
            usage_delta,
            thinking_cut,
            thinking_repeat,
            repeat_cut,
            cut,
            first_token,
        }
    }
}
