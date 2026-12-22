//! The stream's frames out of place, read by the three rules.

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
        _request: CompletionRequest,
    ) -> Result<model::CompletionResponse, ModelError> {
        Err(ModelError::stream(
            model::StreamErrorKind::Provider,
            "unused",
            false,
        ))
    }
    fn stream(&self, _request: CompletionRequest) -> model::BoxStream {
        let frames = std::mem::take(&mut *self.0.lock().expect("frames lock"));
        Box::pin(futures::stream::iter(frames.into_iter().map(Ok)))
    }
}

/// What the reader makes of `frames`.
async fn read(frames: Vec<StreamEvent>) -> StreamOutcome {
    read_asked(frames, "", None, None).await
}

/// What the reader makes of `frames` that continue the reply `prior`, for a
/// request of `max_tokens` and a thinking allowance of `think_limit` tokens.
async fn read_asked(
    frames: Vec<StreamEvent>,
    prior: &str,
    think_limit: Option<usize>,
    max_tokens: Option<u32>,
) -> StreamOutcome {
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
        max_tokens,
        tool_choice: ToolChoice::Auto,
    };
    consume_stream(
        &runner.core,
        StreamAsk {
            request,
            think_limit,
            budget: StreamBudget::OFF,
            prior,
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

/// The block a looping thought says again and again.
const BLOCK: &str = "Let me look at the configuration file once more and see what it says about retries.\n\
    The loader reads it at startup and never again, so a change needs a restart of the whole agent.\n";

/// The report of a stream that is read to its end: what was asked of it, how
/// much it delivered, and what its watches saw.
#[tokio::test]
async fn the_report_states_what_was_asked_and_what_arrived() {
    let stream = read_asked(
        vec![
            StreamEvent::ThinkingDelta("Hmm.\n".into()),
            StreamEvent::TextDelta("Hello there.".into()),
            StreamEvent::Done {
                usage: Usage::default(),
                stop: None,
            },
        ],
        "",
        Some(512),
        Some(10_240),
    )
    .await;
    let report = stream.watch.expect("a report");
    assert_eq!(report.rules, watch_report::REPEAT_RULES);
    assert_eq!(report.think_limit, Some(512));
    assert_eq!(report.max_tokens, Some(10_240));
    assert_eq!((report.thought_bytes, report.text_bytes), (5, 12));
    assert_eq!(report.fired, None);
    assert!(report.thinking.is_some() && report.text.is_some());
    let silent = read(vec![]).await.watch.expect("a report");
    assert_eq!((silent.thinking, silent.text), (None, None));
}

/// A loop in a thought is reported at the byte it began, however the thought
/// was split into blocks by signatures: its sample is the loop's own text.
#[tokio::test]
async fn a_thought_loop_is_reported_across_the_blocks_of_the_thought() {
    let intro = "I start by reading the task again.\n";
    let sample = format!("{BLOCK}{BLOCK}")
        .chars()
        .take(200)
        .collect::<String>();
    let frames = |split_before_third: bool| {
        let mut frames = vec![StreamEvent::ThinkingDelta(format!("{intro}{BLOCK}{BLOCK}"))];
        if split_before_third {
            frames.push(StreamEvent::SignatureDelta("sig".into()));
        }
        frames.push(StreamEvent::ThinkingDelta(BLOCK.into()));
        frames
    };
    for split in [false, true] {
        let stream = read(frames(split)).await;
        assert_eq!(
            stream.stop,
            Some(StreamStop::ThinkingRepeated {
                thought: (intro.len() + 3 * BLOCK.len()) / model::estimate::PROSE_BYTES_PER_TOKEN,
                looped: 2 * BLOCK.len() / model::estimate::PROSE_BYTES_PER_TOKEN,
            }),
            "split: {split}"
        );
        let found = stream.watch.expect("a report").fired.expect("a loop");
        assert_eq!(found.stream, watch_report::WatchedStream::Thinking);
        assert_eq!(found.rule, watch_report::RepeatRule::Paragraph);
        assert_eq!(found.at, intro.len() + BLOCK.len(), "split: {split}");
        assert_eq!(found.sample, sample, "split: {split}");
    }
}

/// A loop in a reply that continues a reply cut at the length limit is
/// counted in the stream's own text, and the carried text is not.
#[tokio::test]
async fn a_text_loop_is_reported_in_the_streams_own_text() {
    let said = format!("{BLOCK}\n");
    let stream = read_asked(
        vec![StreamEvent::TextDelta(format!("{said}{said}"))],
        &said,
        None,
        None,
    )
    .await;
    assert!(matches!(stream.stop, Some(StreamStop::TextRepeated { .. })));
    let report = stream.watch.expect("a report");
    let found = report.fired.expect("a loop");
    assert_eq!(found.stream, watch_report::WatchedStream::Text);
    assert_eq!(found.at, 0, "the whole continuation is the loop");
    assert_eq!(
        found.sample,
        format!("{said}{said}")
            .chars()
            .take(200)
            .collect::<String>()
    );
    assert_eq!(report.text_bytes, 2 * said.len());
}

/// A call the stream began ends what is read, and the report says where.
#[tokio::test]
async fn the_first_call_is_where_the_watches_stop_reading() {
    let stream = read(vec![
        StreamEvent::TextDelta("Here.".into()),
        start("a", "read"),
        start("b", "read"),
        StreamEvent::TextDelta("More.".into()),
    ])
    .await;
    let report = stream.watch.expect("a report");
    let off = report.text.expect("a text").off.expect("off");
    assert_eq!(off.why, watch_report::WatchOffWhy::CallBegun);
    assert_eq!(off.at, 5, "the first call's, not the second's");
}
