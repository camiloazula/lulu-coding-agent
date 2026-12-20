//! Each request the run sends is bounded by `RequestStart` and `RequestEnd`,
//! numbered as its iteration, with its own usage, how its stream ended and
//! the stop reason; the calls its reply makes come after its end. (A cut or
//! a repeat stopped by the run, and a refusal sent again after a compaction,
//! are pinned beside their own guards: `thinking_cutoff`, `thinking_repeat`,
//! `repeat_cutoff`, `in_turn_compaction`.)

use std::fmt::Write as _;

use super::jittery_thought::{flooding_thought, fresh_prose, jittery_thought};
use super::*;

fn noop() -> Tool<()> {
    Tool::from_def(
        ToolDef::new("noop", "test tool", serde_json::json!({"type": "object"})),
        |_deps: (), _args| Box::pin(async { Ok::<_, String>("ok".to_string()) }),
    )
    .read_only()
}

fn runner(model: ScriptedModel) -> Arc<Runner<(), String>> {
    Arc::new(
        Runner::<(), String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(noop())
            .build()
            .expect("test agent has a model"),
    )
}

/// Every event of a run on `model`, to its end.
async fn events_of(model: ScriptedModel) -> Vec<RunEvent<String>> {
    let (mut rx, handle) = runner(model).run_stream((), "go", vec![]);
    let mut events = Vec::new();
    while let Some(event) = rx.recv().await {
        events.push(event);
    }
    let _ = handle.await;
    events
}

#[tokio::test]
async fn each_request_has_its_start_and_its_end_with_its_own_usage() {
    let mut first = call_turn("c1", "noop", "{}");
    first.pop();
    first.push(StreamEvent::Done {
        usage: Usage {
            input_tokens: 900,
            output_tokens: 12,
            cache_read_tokens: 0,
            cache_creation_tokens: 900,
        },
        stop: Some(StopReason::ToolUse),
    });
    let second = vec![
        StreamEvent::TextDelta("done".into()),
        StreamEvent::Done {
            usage: Usage {
                input_tokens: 1_000,
                output_tokens: 3,
                cache_read_tokens: 900,
                cache_creation_tokens: 100,
            },
            stop: Some(StopReason::EndTurn),
        },
    ];
    let events = events_of(ScriptedModel::new(vec![first, second])).await;
    let mut seen = Vec::new();
    for event in &events {
        match event {
            RunEvent::RequestStart { n, model, .. } => {
                assert!(!model.is_empty());
                seen.push(format!("start {n}"));
            }
            RunEvent::RequestEnd {
                n,
                ending,
                usage,
                cache_reported,
                usage_reported,
                first_token_ms,
                stop,
                broke,
                watch,
            } => {
                assert!(first_token_ms.is_some(), "the model began answering");
                assert!(watch.is_some(), "every stream is reported on");
                assert!(cache_reported, "the closing frame reported it");
                assert!(usage_reported, "and it carried a count");
                assert_eq!(*broke, None, "the stream did not break");
                seen.push(format!(
                    "end {n} {ending:?}: {} in, {} out, {} read, {} written, {}",
                    usage.input_tokens,
                    usage.output_tokens,
                    usage.cache_read_tokens,
                    usage.cache_creation_tokens,
                    stop.as_ref().map_or("unreported", StopReason::as_str),
                ));
            }
            RunEvent::ToolStart { call_id, .. } => seen.push(format!("call {call_id}")),
            _ => {}
        }
    }
    assert_eq!(
        seen,
        [
            "start 1",
            "end 1 Answered: 900 in, 12 out, 0 read, 900 written, tool_use",
            "call c1",
            "start 2",
            "end 2 Answered: 1000 in, 3 out, 900 read, 100 written, end_turn",
        ]
    );
    // The run's total is its tokens in and out; the cache stays with each
    // request.
    let total = events
        .iter()
        .find_map(|event| match event {
            RunEvent::Done { usage } => Some(usage.clone()),
            _ => None,
        })
        .expect("the run is done");
    assert_eq!((total.input_tokens, total.output_tokens), (1_900, 15));
    assert_eq!(
        (total.cache_read_tokens, total.cache_creation_tokens),
        (0, 0)
    );
}

/// A request the server fails ends `Failed`; no other is sent.
#[tokio::test]
async fn a_server_error_ends_its_request_failed() {
    let events = events_of(ScriptedModel::new(vec![text_turn("unused")]).failing(&[0])).await;
    assert_eq!(endings(&events), [(1, RequestEnding::Failed)]);
}

/// A stream that breaks mid-call ends `Failed`, and the request sent again
/// is the next one.
#[tokio::test]
async fn a_broken_stream_sent_again_is_the_next_request() {
    let model = ScriptedModel::new(vec![
        call_turn("c1", "noop", "{}"),
        call_turn("c1", "noop", "{}"),
        text_turn("done"),
    ])
    .truncating(&[0]);
    let events = events_of(model).await;
    assert_eq!(
        endings(&events),
        [
            (1, RequestEnding::Failed),
            (2, RequestEnding::Answered),
            (3, RequestEnding::Answered)
        ]
    );
}

/// A run cancelled while its request streams sends no end for it.
#[tokio::test]
async fn a_cancelled_request_sends_no_end() {
    let (mut rx, handle) = runner(ScriptedModel::new(vec![text_turn("unused")]).hanging(&[0]))
        .run_stream((), "go", vec![]);
    loop {
        match rx.recv().await {
            Some(RunEvent::RequestStart { n: 1, .. }) => break,
            Some(_) => {}
            None => panic!("the request starts"),
        }
    }
    handle.abort();
    let mut rest = Vec::new();
    while let Some(event) = rx.recv().await {
        rest.push(event);
    }
    assert!(endings(&rest).is_empty());
}

/// The report of request `n`'s end.
fn report_of(events: &[RunEvent<String>], request: u32) -> WatchReport {
    events
        .iter()
        .find_map(|event| match event {
            RunEvent::RequestEnd { n, watch, .. } if *n == request => watch.clone(),
            _ => None,
        })
        .map(|report| *report)
        .expect("the request's end carries a report")
}

fn thinking_turn(thought: &[&str], answer: &str) -> Vec<StreamEvent> {
    thought
        .iter()
        .map(|delta| StreamEvent::ThinkingDelta((*delta).to_string()))
        .chain(text_turn(answer))
        .collect()
}

/// A thought that writes `<tool_call>` as text switches its watch off, and
/// the request's report says at which byte (the start of the line that did).
#[tokio::test]
async fn the_report_says_where_the_thinking_watch_went_off() {
    let (lead, called, after) = (
        "First I plan the work.\n",
        "Then I write <tool_call> as text.\n",
        "And go on.\n",
    );
    let events = events_of(ScriptedModel::new(vec![thinking_turn(
        &[lead, called, after],
        "done",
    )]))
    .await;
    let report = report_of(&events, 1);
    let thinking = report.thinking.expect("it thought");
    assert_eq!(
        thinking.off,
        Some(WatchOff {
            why: WatchOffWhy::ToolCallText,
            at: lead.len(),
        })
    );
    assert_eq!(
        report.thought_bytes,
        lead.len() + called.len() + after.len()
    );
    assert_eq!(report.fired, None, "nothing was cut");
    assert_eq!(report.rules, REPEAT_RULES);
    assert_eq!(report.text.expect("it answered").off, None);
}

/// A thought that loops is stopped, and the report names the rule that found
/// it, where the loop began, its period and the start of it.
#[tokio::test]
async fn the_report_names_the_rule_that_cut_a_loop_in_a_thought() {
    const BLOCK: &str = "Actually, the context tells me a lot about the whole file, so let me look at it again.\n\
        I used the fetch tool to get specific pages, so let me check the spilled outputs and my own calls.\n";
    let looped = [BLOCK, BLOCK, BLOCK];
    let events = events_of(ScriptedModel::new(vec![
        thinking_turn(&looped, "unused"),
        text_turn("done"),
    ]))
    .await;
    assert_eq!(
        endings(&events),
        [(1, RequestEnding::Stopped), (2, RequestEnding::Answered)]
    );
    let report = report_of(&events, 1);
    let found = report.fired.expect("the loop was cut");
    assert_eq!(found.stream, WatchedStream::Thinking);
    assert_eq!(found.rule, RepeatRule::Paragraph);
    assert_eq!((found.at, found.period), (BLOCK.len(), BLOCK.len()));
    assert_eq!(found.copies, 3);
    assert_eq!(
        found.sample,
        format!("{BLOCK}{BLOCK}")
            .chars()
            .take(200)
            .collect::<String>(),
        "the loop's own text from its second copy"
    );
    let view = report.thinking.expect("it thought");
    let top = view.top_line.expect("a line said again");
    assert_eq!(top.copies, 3);
    assert!(top.text.starts_with("Actually, the context"), "{top:?}");
    assert_eq!(report.text, None, "the first request said no text");
    // The request that answered saw no loop.
    assert_eq!(report_of(&events, 2).fired, None);
}

/// A call the model began ends what the text and thought watches read, and
/// the report says at which byte.
#[tokio::test]
async fn the_report_says_where_a_call_ended_the_reading() {
    let mut first = vec![
        StreamEvent::ThinkingDelta("A thought.\n".to_string()),
        StreamEvent::TextDelta("Some more words.".to_string()),
    ];
    first.extend(call_turn("c1", "noop", "{}"));
    let events = events_of(ScriptedModel::new(vec![first, text_turn("done")])).await;
    let report = report_of(&events, 1);
    let call_began = |at| {
        Some(WatchOff {
            why: WatchOffWhy::CallBegun,
            at,
        })
    };
    assert_eq!(report.thinking.expect("a thought").off, call_began(11));
    assert_eq!(report.text.expect("a text").off, call_began(16));
}

/// A thought that loops with no exact copy is cut by the stale meter, and the
/// report names the rule, the stream, how many words the bar counted and the
/// highest the meter's three bars rose.
#[tokio::test]
async fn the_report_names_the_stale_meter_when_it_cuts_a_thought() {
    let deltas = jittery_thought();
    let thought: Vec<&str> = deltas.iter().map(String::as_str).collect();
    let events = events_of(ScriptedModel::new(vec![
        thinking_turn(&thought, "unused"),
        text_turn("done"),
    ]))
    .await;
    assert_eq!(
        endings(&events),
        [(1, RequestEnding::Stopped), (2, RequestEnding::Answered)]
    );
    let report = report_of(&events, 1);
    assert_eq!(report.rules, REPEAT_RULES);
    let found = report.fired.expect("the loop was cut");
    assert_eq!(found.stream, WatchedStream::Thinking);
    // (Its copies each say a counter and a few words of its own order, so the
    // tally reaches its bar in the 20th copy of 40, before the streak does.)
    assert_eq!(found.rule, RepeatRule::StaleTally);
    assert_eq!(found.copies, 300, "{found:?}: the tally's bar, in words");
    assert!(found.at > 0 && found.period > 0, "{found:?}");
    assert!(!found.sample.is_empty());
    let peak = report
        .thinking
        .expect("it thought")
        .stale
        .expect("the meter counted words");
    assert!(peak.tally >= 300, "{peak:?}");
    assert!(
        peak.tally_at >= found.at,
        "{peak:?} after the stale stretch began at {}",
        found.at
    );
    assert!(report.thought_bytes < deltas.iter().map(String::len).sum::<usize>());
}

/// A thought that floods is cut by the wordless run, and the report says so.
#[tokio::test]
async fn the_report_names_the_wordless_run_when_it_cuts_a_flood() {
    let deltas = flooding_thought();
    let thought: Vec<&str> = deltas.iter().map(String::as_str).collect();
    let events = events_of(ScriptedModel::new(vec![
        thinking_turn(&thought, "unused"),
        text_turn("done"),
    ]))
    .await;
    let found = report_of(&events, 1).fired.expect("the flood was cut");
    assert_eq!(found.rule, RepeatRule::Wordless);
    assert_eq!(found.period, 2048);
    assert!(
        found.sample.chars().all(|ch| ch == '.' || ch == '\n'),
        "{:?}",
        found.sample
    );
}

/// The reply's meter only records: a reply that is mostly lines it has said
/// before, with no block of them coming round, is answered whole, and the
/// report holds the highest its three bars rose.
#[tokio::test]
async fn the_reply_meter_records_its_peak_and_never_cuts() {
    let lines = [
        "The grounding check says the search found hits for plugins.",
        "But I counted the plugin crates in the manifest and found some.",
        "Let me look at the grep output again and work out the pattern.",
    ];
    let mut answer = fresh_prose(0, 200);
    for copy in 0..40usize {
        // Each round is the three lines in an order that changes, so no block
        // of lines comes round three times back to back.
        let order = [
            [0, 1, 2],
            [1, 0, 2],
            [0, 2, 1],
            [2, 1, 0],
            [1, 2, 0],
            [2, 0, 1],
        ][copy % 6];
        for at in order {
            answer.push_str(lines[at]);
            answer.push('\n');
        }
        let _ = writeln!(answer, "(round {copy} of the notes)");
    }
    let events = events_of(ScriptedModel::new(vec![text_turn(&answer)])).await;
    assert_eq!(endings(&events), [(1, RequestEnding::Answered)]);
    let report = report_of(&events, 1);
    assert_eq!(report.fired, None, "the reply meter never cuts");
    let text = report.text.expect("it answered");
    let peak = text.stale.expect("the reply meter read its lines");
    assert!(peak.tally >= 300, "{peak:?}");
    assert!(
        peak.tally_at > 0 && peak.tally_at < report.text_bytes,
        "{peak:?}"
    );
    assert_eq!(report.thinking, None);
}
