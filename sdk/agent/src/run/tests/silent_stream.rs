//! The silent-stream watchdog: a request whose stream delivers no output
//! for too long is stopped, and a slow one that is working is not.
//!
//! Every stream here is scripted events with pauses between them, on a paused
//! clock (the run waits on virtual time), and every tool is a stub: nothing
//! real runs while the clock is paused. What counts as output is judged by the
//! events themselves (`StreamEvent::is_output`), never by which server sent
//! them, so an empty delta and a usage update stand for the keepalives of any
//! engine.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::jittery_thought::fresh_prose;
use super::*;

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// A stub tool named `name` that counts its calls.
fn stub(name: &str, calls: &Arc<AtomicUsize>) -> Tool<CapabilityContext> {
    let calls = calls.clone();
    Tool::from_def(
        ToolDef::new(
            name,
            "a stub",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |_ctx: CapabilityContext, _args: serde_json::Value| {
            let calls = calls.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok::<String, String>(r#"{"code":"ok"}"#.to_string())
            }
        },
    )
    .read_only()
}

struct Run {
    result: RunResult<String>,
    requests: Vec<CompletionRequest>,
    events: Vec<RunEvent<String>>,
    elapsed: Duration,
    read: Arc<AtomicUsize>,
    bash: Arc<AtomicUsize>,
}

/// Run `prompt` against `model` with stub `read` and `bash` tools, on the
/// paused clock.
async fn run(model: ScriptedModel, prompt: &str) -> Run {
    let requests = model.requests.clone();
    let read = Arc::new(AtomicUsize::new(0));
    let bash = Arc::new(AtomicUsize::new(0));
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(stub("read", &read))
            .tool(stub("bash", &bash))
            .build()
            .expect("test agent has a model"),
    );
    let (tx, mut rx) = mpsc::channel(4096);
    let started = tokio::time::Instant::now();
    let result = agent
        .run_request(
            CapabilityContext::detached(),
            RunRequest::prompt(prompt).events(tx),
        )
        .await
        .expect("the run ends");
    let elapsed = started.elapsed();
    let mut events = Vec::new();
    while let Ok(event) = rx.try_recv() {
        events.push(event);
    }
    let requests = requests.lock().unwrap().clone();
    Run {
        result,
        requests,
        events,
        elapsed,
        read,
        bash,
    }
}

fn start(id: &str, name: &str) -> StreamEvent {
    StreamEvent::ToolCallStart {
        id: id.into(),
        name: name.into(),
    }
}

fn args(id: &str, fragment: &str) -> StreamEvent {
    StreamEvent::ToolCallArgsDelta {
        id: id.into(),
        fragment: fragment.into(),
    }
}

fn end(id: &str) -> StreamEvent {
    StreamEvent::ToolCallEnd { id: id.into() }
}

/// What a server that withholds a call it is still writing sends: the text and
/// two whole calls, then nothing a reader could use. The scripted stream says
/// nothing more, ever, after these frames.
fn whole_calls_then_nothing() -> Vec<StreamEvent> {
    vec![
        StreamEvent::TextDelta("Let me look at both.".into()),
        start("r1", "read"),
        args("r1", r#"{"path":"a.rs"}"#),
        end("r1"),
        start("b1", "bash"),
        args("b1", r#"{"command":"ls"}"#),
        end("b1"),
    ]
}

fn nudges(events: &[RunEvent<String>]) -> Vec<(crate::NudgeKind, String)> {
    events
        .iter()
        .filter_map(|event| match event {
            RunEvent::Nudged {
                kind,
                text: Some(text),
                ..
            } => Some((*kind, text.clone())),
            _ => None,
        })
        .collect()
}

fn quiet(events: &[RunEvent<String>]) -> Vec<Option<u64>> {
    events
        .iter()
        .filter_map(|event| match event {
            RunEvent::StreamQuiet { quiet_ms } => Some(*quiet_ms),
            _ => None,
        })
        .collect()
}

/// The incident of session 1ead766d, as events: whole calls, then a stream
/// that delivers nothing a reader counts (empty deltas and usage updates stand
/// for its keepalives). The request ends 180 s after the last real output,
/// both whole calls run, and the next request is not the one that was cut.
#[tokio::test(start_paused = true)]
async fn a_stream_that_goes_silent_after_whole_calls_is_cut_and_the_calls_run() {
    let mut first = whole_calls_then_nothing();
    let output_frames = first.len();
    for n in 0..30 {
        first.push(if n % 2 == 0 {
            StreamEvent::TextDelta(String::new())
        } else {
            StreamEvent::UsageUpdate {
                input: 40_000,
                output: 0,
            }
        });
    }
    let mut delays = vec![Duration::ZERO; output_frames];
    delays.extend(std::iter::repeat_n(secs(20), 30));
    let model = ScriptedModel::new(vec![first, text_turn("both ran")])
        .with_frame_delays(0, delays)
        .silent_after(0);
    let run = run(model, "look at a.rs").await;

    assert_eq!(run.result.end, RunEnd::Output("both ran".into()));
    assert_eq!(
        endings(&run.events),
        [(1, RequestEnding::Stopped), (2, RequestEnding::Answered)]
    );
    assert!(
        run.elapsed >= secs(180) && run.elapsed < secs(200),
        "cut 180 s after the last output, not at the 600 s ceiling or never: {:?}",
        run.elapsed
    );
    assert_eq!(run.read.load(Ordering::SeqCst), 1, "the whole read ran");
    assert_eq!(run.bash.load(Ordering::SeqCst), 1, "the whole bash ran");
    assert_eq!(run.requests.len(), 2);
    assert_ne!(
        serde_json::to_value(&run.requests[1].messages).unwrap(),
        serde_json::to_value(&run.requests[0].messages).unwrap(),
        "the cut request is never sent again as it was"
    );
    let said = nudges(&run.events);
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].0, crate::NudgeKind::CallCut);
    assert!(
        said[0]
            .1
            .starts_with("Lulu stopped your last reply after 18"),
        "{}",
        said[0].1
    );
    assert!(
        said[0].1.contains("their results are above"),
        "{}",
        said[0].1
    );
}

/// A large prompt takes the engine a long time to read: nothing arrives for
/// 400 s, and the request completes, since the first output's allowance grows
/// with the prompt. The same wait on a small prompt is a stream cut at about
/// the silence limit.
#[tokio::test(start_paused = true)]
async fn a_slow_first_token_on_a_large_prompt_completes() {
    // About 20,000 tokens: 180 s + 15 s a thousand is 480 s.
    let big = "word ".repeat(16_000);
    let model = ScriptedModel::new(vec![text_turn("done")])
        .with_frame_delays(0, vec![secs(400), Duration::ZERO]);
    let run = run(model, &big).await;
    assert_eq!(run.result.end, RunEnd::Output("done".into()));
    assert_eq!(endings(&run.events), [(1, RequestEnding::Answered)]);
    assert_eq!(run.requests.len(), 1);
    assert!(run.elapsed >= secs(400));
    assert!(nudges(&run.events).is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_same_wait_on_a_small_prompt_is_cut() {
    let model = ScriptedModel::new(vec![text_turn("never read"), text_turn("done")])
        .with_frame_delays(0, vec![secs(400), Duration::ZERO]);
    let run = run(model, "hi").await;
    assert_eq!(run.result.end, RunEnd::Output("done".into()));
    assert_eq!(
        endings(&run.events),
        [(1, RequestEnding::Stopped), (2, RequestEnding::Answered)]
    );
    assert!(run.elapsed < secs(300), "{:?}", run.elapsed);
    let said = nudges(&run.events);
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].0, crate::NudgeKind::CallCut);
}

/// Reasoning that streams for longer than the whole budget is output: a piece
/// every 30 s for 900 s completes.
#[tokio::test(start_paused = true)]
async fn reasoning_that_streams_for_longer_than_the_budget_completes() {
    let mut turn: Vec<StreamEvent> = (0..30)
        .map(|n| StreamEvent::ThinkingDelta(format!("{} ", fresh_prose(n * 5, 5))))
        .collect();
    turn.push(StreamEvent::TextDelta("the answer".into()));
    turn.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::EndTurn),
    });
    let delays = vec![secs(30); 30];
    let model = ScriptedModel::new(vec![turn]).with_frame_delays(0, delays);
    let run = run(model, "think about it").await;
    assert_eq!(run.result.end, RunEnd::Output("the answer".into()));
    assert_eq!(endings(&run.events), [(1, RequestEnding::Answered)]);
    assert!(run.elapsed >= secs(900), "{:?}", run.elapsed);
    assert!(nudges(&run.events).is_empty());
}

/// A model whose setting turns the watchdog off is never cut for silence.
#[tokio::test(start_paused = true)]
async fn a_model_with_silence_turned_off_is_never_cut() {
    let model = ScriptedModel::new(vec![text_turn("late")])
        .with_stream_watchdog(model::StreamWatchdog {
            silence_secs: Some(0),
            hard_limit_secs: None,
        })
        .with_frame_delays(0, vec![secs(5_000), Duration::ZERO]);
    let run = run(model, "hi").await;
    assert_eq!(run.result.end, RunEnd::Output("late".into()));
    assert_eq!(endings(&run.events), [(1, RequestEnding::Answered)]);
}

/// The model's own setting moves the limit: 60 s of silence cuts a stream
/// that the default would have waited for.
#[tokio::test(start_paused = true)]
async fn a_shorter_silence_setting_cuts_sooner() {
    let mut first = whole_calls_then_nothing();
    first.truncate(4);
    let model = ScriptedModel::new(vec![first, text_turn("done")])
        .with_stream_watchdog(model::StreamWatchdog {
            silence_secs: Some(60),
            hard_limit_secs: None,
        })
        .silent_after(0);
    let run = run(model, "look").await;
    assert_eq!(run.result.end, RunEnd::Output("done".into()));
    assert!(
        run.elapsed >= secs(60) && run.elapsed < secs(80),
        "{:?}",
        run.elapsed
    );
    assert_eq!(run.read.load(Ordering::SeqCst), 1);
}

/// Text, then 25 s of nothing, then more: one notice that the stream is quiet
/// (once it had been quiet 10 s), and one that it is over before the next
/// text's own event.
#[tokio::test(start_paused = true)]
async fn ten_seconds_of_silence_is_named_once_and_its_end_before_the_next_output() {
    let turn = vec![
        StreamEvent::TextDelta("one".into()),
        StreamEvent::TextDelta(" two".into()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::EndTurn),
        },
    ];
    let model = ScriptedModel::new(vec![turn]).with_frame_delays(0, vec![Duration::ZERO, secs(25)]);
    let run = run(model, "hi").await;
    assert_eq!(run.result.end, RunEnd::Output("one two".into()));
    let said = quiet(&run.events);
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(
        said[0].is_some_and(|ms| (10_000..11_000).contains(&ms)),
        "{said:?}"
    );
    assert_eq!(said[1], None);
    let at = |wanted: &dyn Fn(&RunEvent<String>) -> bool| {
        run.events.iter().position(wanted).expect("the event")
    };
    let over = at(&|event| matches!(event, RunEvent::StreamQuiet { quiet_ms: None }));
    let next = at(&|event| matches!(event, RunEvent::TextDelta(text) if text == " two"));
    assert!(
        over < next,
        "the end of the quiet comes before the output it ends for"
    );
}

/// A stream still reading its prompt (nothing yet) says nothing is quiet.
#[tokio::test(start_paused = true)]
async fn a_stream_with_no_output_yet_has_no_quiet_notice() {
    let model = ScriptedModel::new(vec![text_turn("hi")])
        .with_frame_delays(0, vec![secs(100), Duration::ZERO]);
    let run = run(model, "hi").await;
    assert!(quiet(&run.events).is_empty(), "{:?}", quiet(&run.events));
}

/// A transport that gives up waiting for bytes reads as the same silence: the
/// calls that arrived run, and the request is not sent as it was.
#[tokio::test(start_paused = true)]
async fn a_transport_timeout_reads_as_a_silence_cut() {
    let model =
        ScriptedModel::new(vec![whole_calls_then_nothing(), text_turn("done")]).timing_out(0);
    let run = run(model, "look").await;
    assert_eq!(run.result.end, RunEnd::Output("done".into()));
    assert_eq!(
        endings(&run.events),
        [(1, RequestEnding::Stopped), (2, RequestEnding::Answered)]
    );
    assert_eq!(run.read.load(Ordering::SeqCst), 1);
    assert_eq!(run.bash.load(Ordering::SeqCst), 1);
    assert_eq!(nudges(&run.events).len(), 1);
}

/// With the watchdog off the transport's own error stands, as before.
#[tokio::test(start_paused = true)]
async fn a_transport_timeout_with_the_watchdog_off_is_an_error() {
    let model = ScriptedModel::new(vec![whole_calls_then_nothing()])
        .with_stream_watchdog(model::StreamWatchdog {
            silence_secs: Some(0),
            hard_limit_secs: None,
        })
        .timing_out(0);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .build()
            .expect("test agent has a model"),
    );
    let result = agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("hi"))
        .await;
    assert!(result.is_err(), "the transport's error ends the turn");
    assert_eq!(requests.lock().unwrap().len(), 1);
}
