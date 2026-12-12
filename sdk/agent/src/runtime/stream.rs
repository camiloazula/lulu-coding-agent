use std::collections::HashMap;
use std::ops::ControlFlow;

use tracing::Instrument;

use capabilities_core::ToolIdentity;
use model::{CompletionRequest, StopReason, StreamEvent, Usage};

use super::args_repeat::ArgsRepeatWatch;
use super::cut_reply::RunCut;
use super::event_sink::Events;
use super::repetition::RepeatWatch;
use super::stream_watch::{StreamBudget, StreamWatch};
use super::tool_dispatch::{calling_verb, resolve_tool_name};
use super::{AgentError, Deps, RunEvent, RunnerCore};

/// The accumulated state of one consumed model-completion stream, returned by
/// [`consume_stream`] so the run loop can assemble the assistant message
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
    /// The calls the reply began, in the order they began.
    pub(super) calls: Vec<StreamedCall>,
    /// Whether a terminal `Done` frame arrived; if not, the reader folded
    /// the last cumulative `UsageUpdate` into `usage_delta` instead.
    pub(super) saw_done: bool,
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
    /// Why the run stopped this stream itself, rather than reading it to its
    /// end; `None` for a stream that ended on its own. At most one reason:
    /// each stops the stream where it is found.
    pub(super) stop: Option<StreamStop>,
    /// How long the model took to begin answering (its first text, thought
    /// or tool call), as the `gen_ai.call` span measures it; `None` when it
    /// never did.
    pub(super) first_token: Option<std::time::Duration>,
}

/// Why the run stopped a stream itself (see [`consume_stream`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum StreamStop {
    /// The thinking passed its limit: `thought` tokens streamed against
    /// `limit`. The reply is unfinished and is not to be recorded: the run
    /// asks again as [`super::thinking_stop::ThinkingRecovery`] says.
    ThinkingTooLong { thought: usize, limit: usize },
    /// The thinking began to repeat itself (the `RepeatWatch` on the
    /// thinking) after `thought` tokens, `looped` of them the loop. As a
    /// thinking cut, the reply is unfinished and is not to be recorded.
    ThinkingRepeated { thought: usize, looped: usize },
    /// The reply began to repeat itself (`RepeatWatch`): `dropped` tokens (at
    /// the prose rate) and `bytes` bytes of it were dropped. The reply is
    /// whole as it stands: `text_buf` ends where the loop began and the stop
    /// is a natural one. A loop that began in the text a length-limit
    /// continuation carries cuts only the continuation: all of it is dropped
    /// and the carried text stays as it was (it holds the copies the rule
    /// allows before a third).
    TextRepeated { dropped: usize, bytes: usize },
    /// The stream was silent past its budget, or a call's arguments looped,
    /// while a call may have been under way ([`RunCut`]). A transport that
    /// timed out waiting for bytes reads as the first. The reply is
    /// unfinished: the calls that arrived whole are kept and the rest
    /// dropped ([`super::cut_reply`]).
    Cut(RunCut),
}

/// One tool call as the stream wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StreamedCall {
    pub(super) id: String,
    pub(super) name: String,
    /// The arguments as they arrived: JSON text, perhaps cut.
    pub(super) args: String,
    /// Its end frame arrived: a call with no arguments at all is whole only
    /// if it was ended (the stream cut short is silent about it).
    pub(super) ended: bool,
    /// How many bytes of the reply's text had arrived when it began: where
    /// the call sat in the text. A server that took quoted text for a call
    /// delivers it in the middle of the answer
    /// ([`super::quoted_call::took_text_for_a_call`]).
    pub(super) text_at: usize,
}

impl StreamedCall {
    /// A call that arrived whole from somewhere other than a stream (the
    /// text of a reply, a resumed history): ended, at the start of the text.
    pub(super) fn whole(id: String, name: String, args: String) -> Self {
        Self {
            id,
            name,
            args,
            ended: true,
            text_at: 0,
        }
    }
}

/// The call `id` of `calls`, if the reply began one.
pub(super) fn call_by_id<'a>(calls: &'a [StreamedCall], id: &str) -> Option<&'a StreamedCall> {
    calls.iter().find(|call| call.id == id)
}

/// [`call_by_id`], to add to.
fn call_by_id_mut<'a>(calls: &'a mut [StreamedCall], id: &str) -> Option<&'a mut StreamedCall> {
    calls.iter_mut().find(|call| call.id == id)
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
        self.stop.is_some()
    }
}

/// What one stream is asked for, and how its reader watches it
/// ([`consume_stream`]).
pub(super) struct StreamAsk<'a> {
    /// The request the stream answers.
    pub(super) request: CompletionRequest,
    /// The thinking allowance in tokens, when the run sets one.
    pub(super) think_limit: Option<usize>,
    /// How long the stream may be silent.
    pub(super) budget: StreamBudget,
    /// The text of the reply cut off at the length limit that this stream
    /// continues; empty otherwise.
    pub(super) prior: &'a str,
}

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
/// ([`StreamStop::TextRepeated`]). It is not watched once a tool call has
/// begun. The arguments of a call that does not write a file are watched
/// instead ([`ArgsRepeatWatch`]).
///
/// The stream is also timed (`budget`, [`StreamWatch`]): one that delivers
/// no output ([`StreamEvent::is_output`]) for longer than its budget is
/// dropped on the spot ([`StreamStop::Cut`]), and after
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
/// ([`StreamStop::ThinkingTooLong`]). Whatever the half-reply held (its
/// text, a tool call it had begun) is the caller's to discard; nothing
/// here records anything. A `RepeatWatch` reads the thinking whatever the
/// limit is: a thought that says a block a third time, back to back, is
/// a loop the limit would otherwise be the only end of (the 2026-11-06
/// session spent its whole allowance on three sentences coming round, and
/// a thought with no limit would never end), so the stream is dropped
/// there instead ([`StreamStop::ThinkingRepeated`]). How the run goes on
/// is [`super::thinking_stop::ThinkingRecovery`]'s. With no `think_limit` only
/// the watch ends a thought.
pub(super) async fn consume_stream<D: Deps>(
    runner: &RunnerCore<D>,
    ask: StreamAsk<'_>,
    iter_span: &tracing::Span,
    events: &Events,
) -> StreamOutcome {
    use futures::StreamExt;

    let StreamAsk {
        request: req,
        think_limit,
        budget,
        prior,
    } = ask;
    let mut read = StreamReader::new(think_limit, prior);
    let mut first_token: Option<std::time::Duration> = None;

    let result: Result<(), AgentError> = async {
        let sent = std::time::Instant::now();
        let mut watch = StreamWatch::new(budget, tokio::time::Instant::now());
        let mut stream = runner.model.stream(req);
        loop {
            let next = match watch.next_wake() {
                None => stream.next().await,
                Some(wake) => tokio::select! {
                    next = stream.next() => next,
                    () = tokio::time::sleep_until(wake) => {
                        let now = tokio::time::Instant::now();
                        if let Some(silent) = watch.expired(now) {
                            read.stop = Some(StreamStop::Cut(silent));
                            break;
                        }
                        if let Some(quiet_ms) = watch.quiet_due(now) {
                            events.send(RunEvent::StreamQuiet { quiet_ms: Some(quiet_ms) }).await;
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
                    read.stop = Some(StreamStop::Cut(RunCut::Silent {
                        waited: watch.silent_for(tokio::time::Instant::now()),
                        output_started: watch.output_started(),
                    }));
                    break;
                }
                event => event.map_err(AgentError::Model)?,
            };
            if event.is_output() {
                if first_token.is_none() {
                    first_token = Some(sent.elapsed());
                }
                if watch.output(tokio::time::Instant::now()) {
                    events.send(RunEvent::StreamQuiet { quiet_ms: None }).await;
                }
            }
            let read_on = match event {
                StreamEvent::TextDelta(delta) => read.text(events, delta).await,
                StreamEvent::ThinkingDelta(delta) => read.thinking(events, delta).await,
                StreamEvent::SignatureDelta(delta) => {
                    read.cur_sig.push_str(&delta);
                    ControlFlow::Continue(())
                }
                StreamEvent::ToolCallStart { id, name } => {
                    read.call_start(runner, events, id, name).await;
                    ControlFlow::Continue(())
                }
                StreamEvent::ToolCallArgsDelta { id, fragment } => read.call_delta(&id, &fragment),
                StreamEvent::ToolCallEnd { id } => {
                    read.call_end(id);
                    ControlFlow::Continue(())
                }
                StreamEvent::UsageUpdate { input, output } => {
                    read.usage(events, input, output).await;
                    ControlFlow::Continue(())
                }
                StreamEvent::Done {
                    usage,
                    stop: reason,
                } => {
                    read.done(&usage, reason);
                    ControlFlow::Continue(())
                }
            };
            if read_on.is_break() {
                break;
            }
        }
        Ok(())
    }
    .instrument(iter_span.clone())
    .await;

    read.finish(result, first_token)
}

/// What [`consume_stream`] has read of a stream so far, with one method per
/// kind of frame. A method that stops the stream sets `stop` and breaks.
struct StreamReader<'a> {
    /// The thinking allowance in tokens, when the run sets one.
    think_limit: Option<usize>,
    /// The text of the reply cut off at the length limit that this stream
    /// continues; empty otherwise.
    prior: &'a str,
    text_buf: String,
    /// Extended thinking arrives as one or more blocks, each ending
    /// with its own signature. Concatenating every delta into one
    /// buffer and joining the signatures yields a block whose signature
    /// fails to validate when replayed next turn — keep each block's
    /// content paired with its signature instead. `cur_*` holds the
    /// block in progress; a thinking delta that arrives after the
    /// current block's signature closed begins a new block.
    think_blocks: Vec<(String, String)>,
    cur_think: String,
    cur_sig: String,
    calls: Vec<StreamedCall>,
    /// The calls whose end arrived before their start: one that starts
    /// later is ended.
    ended_early: Vec<String>,
    args_watch: HashMap<String, ArgsRepeatWatch>,
    stop: Option<StreamStop>,
    /// Usage bookkeeping for this iteration. Built-in providers emit a
    /// terminal `Done`; the fallback in `finish` covers custom/out-of-tree
    /// streams, and a stream the run stopped for thinking too long,
    /// so the turn total doesn't silently lose this iteration's
    /// tokens.
    saw_done: bool,
    usage_reported: bool,
    last_stream_usage: Option<(u32, u32)>,
    /// Why this iteration's generation stopped. The terminal text path
    /// continues a `MaxTokens` reply itself (and ends the turn incomplete
    /// when it is cut off again); both terminal paths thread it to
    /// `before_finish` so a validator can tell a truncated answer from a
    /// natural stop.
    last_stop: Option<StopReason>,
    usage_delta: Usage,
    thought_bytes: usize,
    repeat: RepeatWatch,
    /// The thinking is a stream of its own: its watch starts empty and
    /// reads none of the text, as the text's reads none of the thinking.
    repeat_think: RepeatWatch,
    streamed_text: usize,
}

impl<'a> StreamReader<'a> {
    fn new(think_limit: Option<usize>, prior: &'a str) -> Self {
        Self {
            think_limit,
            prior,
            text_buf: String::new(),
            think_blocks: Vec::new(),
            cur_think: String::new(),
            cur_sig: String::new(),
            calls: Vec::new(),
            ended_early: Vec::new(),
            args_watch: HashMap::new(),
            stop: None,
            saw_done: false,
            usage_reported: false,
            last_stream_usage: None,
            last_stop: None,
            usage_delta: Usage::default(),
            thought_bytes: 0,
            repeat: RepeatWatch::after(prior),
            repeat_think: RepeatWatch::default(),
            streamed_text: 0,
        }
    }

    /// A delta of the reply's text: shown, kept, and watched for a loop
    /// until a call begins.
    async fn text(&mut self, events: &Events, delta: String) -> ControlFlow<()> {
        events.send(RunEvent::TextDelta(delta.clone())).await;
        self.text_buf.push_str(&delta);
        self.streamed_text += delta.len();
        if self.calls.is_empty() {
            if let Some(keep) = self.repeat.feed(&delta) {
                // `keep` counts from the start of the reply,
                // the text a continuation carries included;
                // only this stream's own text is cut (a
                // frontend holds it as a block of its own
                // when a thought came between).
                let keep = keep.saturating_sub(self.prior.len());
                let bytes = self.streamed_text - keep;
                self.stop = Some(StreamStop::TextRepeated {
                    dropped: bytes / model::estimate::PROSE_BYTES_PER_TOKEN,
                    bytes,
                });
                self.text_buf.truncate(keep);
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    }

    /// A delta of the thinking: shown, kept in its block, counted against
    /// the allowance and watched for a loop until a call begins.
    async fn thinking(&mut self, events: &Events, delta: String) -> ControlFlow<()> {
        // A delta after the current block's signature
        // closed signals the next thinking block — flush
        // the completed one first so signatures stay paired.
        if !self.cur_sig.is_empty() {
            self.think_blocks.push((
                std::mem::take(&mut self.cur_think),
                std::mem::take(&mut self.cur_sig),
            ));
        }
        events.send(RunEvent::ThinkingDelta(delta.clone())).await;
        self.cur_think.push_str(&delta);
        self.thought_bytes += delta.len();
        let thought = self.thought_bytes / model::estimate::PROSE_BYTES_PER_TOKEN;
        if let Some(limit) = self.think_limit.filter(|limit| thought > *limit) {
            self.stop = Some(StreamStop::ThinkingTooLong { thought, limit });
            return ControlFlow::Break(());
        }
        if self.calls.is_empty() {
            if let Some(keep) = self.repeat_think.feed(&delta) {
                let looped = (self.thought_bytes - keep.min(self.thought_bytes))
                    / model::estimate::PROSE_BYTES_PER_TOKEN;
                self.stop = Some(StreamStop::ThinkingRepeated { thought, looped });
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    }

    /// The start of a call `id` to `name`.
    async fn call_start<D: Deps>(
        &mut self,
        runner: &RunnerCore<D>,
        events: &Events,
        id: String,
        name: String,
    ) {
        // A provider may repeat `ToolCallStart` for the
        // same id (e.g. the function name lands in more
        // than one chunk). Record each id once: a second
        // entry would clear the args accumulated so far and
        // emit two `ToolStart`s, dispatching the call twice.
        if call_by_id(&self.calls, &id).is_some() {
            return;
        }
        // Shown while its arguments stream: for an edit
        // or a write, most of the reply.
        let verb = calling_verb(runner, &name);
        events.send(RunEvent::ToolCalling { verb }).await;
        // Only a call that writes no file, and whose
        // tool the run knows by identity, is watched
        // for a loop in its arguments.
        let identity = ToolIdentity::parse(resolve_tool_name(runner, &name));
        if let Some(identity) = identity.filter(|tool| !tool.writes_file()) {
            self.args_watch.insert(
                id.clone(),
                ArgsRepeatWatch::new(identity == ToolIdentity::Bash),
            );
        }
        let ended = self.ended_early.contains(&id);
        self.calls.push(StreamedCall {
            id,
            name,
            args: String::new(),
            ended,
            text_at: self.text_buf.len(),
        });
    }

    /// A fragment of the arguments of call `id`, watched for a loop.
    fn call_delta(&mut self, id: &str, fragment: &str) -> ControlFlow<()> {
        let looped = self
            .args_watch
            .get_mut(id)
            .and_then(|watch| watch.feed(fragment));
        if let Some((copies, bytes)) = looped {
            self.stop = Some(StreamStop::Cut(RunCut::ArgsLoop {
                id: id.to_string(),
                copies,
                bytes,
            }));
        }
        if let Some(call) = call_by_id_mut(&mut self.calls, id) {
            call.args.push_str(fragment);
        }
        if self.stop.is_some() {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    }

    /// The end of call `id`, which may come before its start.
    fn call_end(&mut self, id: String) {
        match call_by_id_mut(&mut self.calls, &id) {
            Some(call) => call.ended = true,
            None => self.ended_early.push(id),
        }
    }

    /// A cumulative count of the request's tokens so far, shown.
    async fn usage(&mut self, events: &Events, input: u32, output: u32) {
        self.last_stream_usage = Some((input, output));
        self.usage_reported |= input > 0 || output > 0;
        events.send(RunEvent::UsageUpdate { input, output }).await;
    }

    /// The closing frame: its usage and why the model stopped.
    fn done(&mut self, usage: &Usage, reason: Option<StopReason>) {
        self.usage_delta.input_tokens += usage.input_tokens;
        self.usage_delta.output_tokens += usage.output_tokens;
        self.usage_delta.cache_read_tokens += usage.cache_read_tokens;
        self.usage_delta.cache_creation_tokens += usage.cache_creation_tokens;
        self.usage_reported |= usage.input_tokens > 0 || usage.output_tokens > 0;
        self.last_stop = reason;
        self.saw_done = true;
    }

    /// What was read, once the stream ended with `result` (`first_token`:
    /// how long the model took to begin answering).
    fn finish(
        mut self,
        result: Result<(), AgentError>,
        first_token: Option<std::time::Duration>,
    ) -> StreamOutcome {
        // Fallback for a stream that ends without a terminal `Done` (a custom
        // stream that closes cleanly, or one the run stopped for thinking too
        // long): fold the last cumulative `UsageUpdate` so this iteration's
        // tokens still land in the turn total. The cut's input rests on it
        // when the stream reported one; otherwise the caller adds the estimate
        // ([`StreamOutcome::cut_without_input`]).
        if !self.saw_done {
            if let Some((input, output)) = self.last_stream_usage {
                self.usage_delta.input_tokens += input;
                self.usage_delta.output_tokens += output;
            }
        }

        // A stream stopped here never reached its `Done`, and what it spent
        // is real output: count the thinking and the text at the prose rate
        // when the engine reported less. (Its input is the stream's own only
        // when it reported it before the cut, as a Messages `message_start`
        // does; a Chat Completions stream reports usage at the end, so the
        // caller adds the estimate: [`StreamOutcome::cut_without_input`].)
        if self.stop.is_some() && !self.saw_done {
            let written: usize = self.calls.iter().map(|call| call.args.len()).sum();
            let spent = (self.thought_bytes + self.streamed_text + written)
                / model::estimate::PROSE_BYTES_PER_TOKEN;
            let spent = u32::try_from(spent).unwrap_or(u32::MAX);
            self.usage_delta.output_tokens = self.usage_delta.output_tokens.max(spent);
        }

        // Close out the final (or only) thinking block.
        if !self.cur_think.is_empty() || !self.cur_sig.is_empty() {
            self.think_blocks.push((self.cur_think, self.cur_sig));
        }

        StreamOutcome {
            result,
            text_buf: self.text_buf,
            think_blocks: self.think_blocks,
            calls: self.calls,
            saw_done: self.saw_done,
            usage_reported: self.usage_reported,
            last_stop: self.last_stop,
            usage_delta: self.usage_delta,
            stop: self.stop,
            first_token,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use model::{CompletionRequest, Model, ModelError, StreamEvent, ToolChoice};
    use tokio::sync::mpsc;

    use super::super::Runner;
    use super::*;

    /// A model whose one stream is the frames it holds.
    struct Frames(Mutex<Vec<StreamEvent>>);

    #[async_trait::async_trait]
    impl Model for Frames {
        #[expect(
            clippy::unnecessary_literal_bound,
            reason = "the trait method returns &str, and this type's name is a fixed literal"
        )]
        fn name(&self) -> &str {
            "frames"
        }
        async fn complete(
            &self,
            _req: CompletionRequest,
        ) -> Result<model::CompletionResponse, ModelError> {
            Err(ModelError::stream(
                model::StreamErrorKind::Provider,
                "unused",
                false,
            ))
        }
        fn stream(&self, _req: CompletionRequest) -> model::BoxStream {
            let frames = std::mem::take(&mut *self.0.lock().expect("frames lock"));
            Box::pin(futures::stream::iter(frames.into_iter().map(Ok)))
        }
    }

    /// What the reader makes of `frames`.
    async fn read(frames: Vec<StreamEvent>) -> StreamOutcome {
        let runner = Runner::<(), String>::builder()
            .model_arc(Arc::new(Frames(Mutex::new(frames))))
            .build()
            .expect("a model");
        let (tx, _rx) = mpsc::channel::<RunEvent<String>>(64);
        let events = Events::new(tx);
        let request = CompletionRequest {
            messages: Vec::new(),
            tools: Vec::new(),
            reasoning: None,
            max_tokens: None,
            tool_choice: ToolChoice::Auto,
        };
        consume_stream(
            &runner.core,
            StreamAsk {
                request,
                think_limit: None,
                budget: StreamBudget::OFF,
                prior: "",
            },
            &tracing::Span::none(),
            &events,
        )
        .await
    }

    fn start(id: &str, name: &str) -> StreamEvent {
        StreamEvent::ToolCallStart {
            id: id.into(),
            name: name.into(),
        }
    }

    fn delta(id: &str, fragment: &str) -> StreamEvent {
        StreamEvent::ToolCallArgsDelta {
            id: id.into(),
            fragment: fragment.into(),
        }
    }

    fn end(id: &str) -> StreamEvent {
        StreamEvent::ToolCallEnd { id: id.into() }
    }

    /// The reader's three rules for frames out of place: a second start of a
    /// call is ignored, arguments for a call that never started are dropped,
    /// and an end that came before its call's start counts once it starts.
    #[tokio::test]
    async fn frames_out_of_place_are_read_by_the_three_rules() {
        let stream = read(vec![
            StreamEvent::TextDelta("Here.".into()),
            start("a", "read"),
            delta("a", "{}"),
            start("a", "write"),
            delta("b", r#"{"lost": true}"#),
            end("c"),
            start("c", "bash"),
            StreamEvent::Done {
                usage: Usage::default(),
                stop: None,
            },
        ])
        .await;
        assert!(stream.result.is_ok());
        assert_eq!(
            stream.calls,
            [
                StreamedCall {
                    id: "a".into(),
                    name: "read".into(),
                    args: "{}".into(),
                    ended: false,
                    text_at: 5,
                },
                StreamedCall {
                    id: "c".into(),
                    name: "bash".into(),
                    args: String::new(),
                    ended: true,
                    text_at: 5,
                },
            ]
        );
    }
}
