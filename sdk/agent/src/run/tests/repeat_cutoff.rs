//! A reply that repeats itself is stopped early (#207): the stream is dropped
//! once a paragraph has been said a third time, the saved reply ends where the
//! loop began, and the run says so once. A normal reply is untouched.

use super::*;

const PARAGRAPH: &str = "The configuration file is read once at startup and never reloaded, so a change needs a restart.";

/// The reply the 2026-10-04 session had, as the ticket describes it (the
/// session itself was not kept): a point made, then one paragraph said again
/// and again, a delta to a paragraph, until the length limit would end it.
fn looping_reply(copies: usize) -> Vec<StreamEvent> {
    let mut turn = vec![StreamEvent::TextDelta("Here is the answer.\n\n".into())];
    turn.extend((0..copies).map(|_| StreamEvent::TextDelta(format!("{PARAGRAPH}\n\n"))));
    turn.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::MaxTokens),
    });
    turn
}

struct Run {
    result: AgentResult<String>,
    requests: Vec<CompletionRequest>,
    events: Vec<RunEvent<String>>,
}

/// Run `turns` with a `read_big` tool.
async fn run(turns: Vec<Vec<StreamEvent>>) -> Run {
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(
                Tool::from_def(
                    ToolDef::new(
                        "read_big",
                        "reads a file",
                        serde_json::json!({"type":"object","properties":{}}),
                    ),
                    |_ctx: CapabilityContext, _args: serde_json::Value| async {
                        Ok::<String, String>("file contents".to_string())
                    },
                )
                .read_only(),
            )
            .build()
            .expect("test agent has a model"),
    );
    let (tx, mut rx) = mpsc::channel(256);
    let result = agent
        .run_request(
            CapabilityContext::detached(),
            RunRequest::prompt("go").events(tx),
        )
        .await
        .expect("the run ends");
    let mut events = Vec::new();
    while let Ok(event) = rx.try_recv() {
        events.push(event);
    }
    let requests = requests.lock().unwrap().clone();
    Run {
        result,
        requests,
        events,
    }
}

fn dropped(run: &Run) -> Vec<(usize, usize)> {
    run.events
        .iter()
        .filter_map(|event| match event {
            RunEvent::RepeatCut { dropped, bytes } => Some((*dropped, *bytes)),
            _ => None,
        })
        .collect()
}

fn streamed(run: &Run) -> usize {
    run.events
        .iter()
        .filter(|event| matches!(event, RunEvent::TextDelta(_)))
        .count()
}

/// A looping reply is stopped on the paragraph's third copy: the model is
/// not read any further, the saved reply holds the paragraph once, and the cut
/// is named once.
#[tokio::test]
async fn a_looping_reply_is_stopped_early_and_ends_where_the_loop_began() {
    // Two hundred copies are scripted; the run reads three.
    let run = run(vec![looping_reply(200)]).await;
    let RunEnd::Output(answer) = &run.result.end else {
        panic!("the reply is the answer: {:?}", run.result.end);
    };
    assert_eq!(answer.matches(PARAGRAPH).count(), 1, "{answer}");
    assert!(answer.contains("Here is the answer."));
    assert_eq!(run.requests.len(), 1, "no second request");
    assert_eq!(
        endings(&run.events),
        [(1, RequestEnding::Stopped)],
        "the run stopped the stream; the reply stands"
    );
    assert_eq!(
        streamed(&run),
        4,
        "the stream was dropped on the third copy, not read to its end"
    );
    let dropped = dropped(&run);
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    // Two copies of the paragraph, in bytes and at the prose rate.
    let loop_bytes = 2 * (PARAGRAPH.len() + 2);
    assert_eq!(
        dropped[0],
        (
            loop_bytes / model::estimate::PROSE_BYTES_PER_TOKEN,
            loop_bytes
        )
    );
    // The stream never reached its `Done`; all it streamed is counted anyway:
    // the intro and the three copies it was read to.
    let streamed_bytes = "Here is the answer.\n\n".len() + 3 * (PARAGRAPH.len() + 2);
    assert_eq!(
        run.result.usage.output_tokens as usize,
        streamed_bytes / model::estimate::PROSE_BYTES_PER_TOKEN,
        "{:?}",
        run.result.usage
    );
}

/// A normal reply that quotes itself once is left alone.
#[tokio::test]
async fn a_reply_that_says_a_paragraph_twice_is_untouched() {
    let reply = format!(
        "{PARAGRAPH}\n\nAnd, to be clear about it:\n\n{PARAGRAPH}\n\nThat is all there is to it."
    );
    let run = run(vec![text_turn(&reply)]).await;
    let RunEnd::Output(answer) = &run.result.end else {
        panic!("the reply is the answer: {:?}", run.result.end);
    };
    assert_eq!(answer.matches(PARAGRAPH).count(), 2, "{answer}");
    assert!(answer.ends_with("That is all there is to it."));
    assert!(dropped(&run).is_empty());
}

/// Text after a tool call has begun is not watched: the call is the reply's
/// point, and a half-trimmed turn must not drop it.
#[tokio::test]
async fn text_after_a_tool_call_began_is_not_watched() {
    let mut turn = vec![
        StreamEvent::ToolCallStart {
            id: "c1".into(),
            name: "read_big".into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: "c1".into(),
            fragment: "{}".into(),
        },
    ];
    turn.extend((0..4).map(|_| StreamEvent::TextDelta(format!("{PARAGRAPH}\n\n"))));
    turn.push(StreamEvent::ToolCallEnd { id: "c1".into() });
    turn.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::ToolUse),
    });
    let run = run(vec![turn, text_turn("alpha-marker")]).await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert!(dropped(&run).is_empty());
    assert!(
        run.events
            .iter()
            .any(|event| matches!(event, RunEvent::ToolStart { .. })),
        "the call ran"
    );
}

/// The loop fixtures (#321): hand-written to the shapes the ticket names, not
/// recorded replies.
const STRADDLE: &str = include_str!("looping_replies/straddle.txt");
const UNBROKEN: &str = include_str!("looping_replies/unbroken_line.txt");
const SHORT_LINES: &str = include_str!("looping_replies/short_lines.txt");
const COPY: &str =
    "Entries are evicted in the order they were written, oldest first, once the cache is full.\n\n";

/// `text` as a model streams it, in pieces of `step` bytes (the fixtures are
/// ASCII), ending naturally.
fn streamed_in(text: &str, step: usize) -> Vec<StreamEvent> {
    let mut turn: Vec<StreamEvent> = text
        .as_bytes()
        .chunks(step)
        .map(|piece| StreamEvent::TextDelta(String::from_utf8_lossy(piece).into_owned()))
        .collect();
    turn.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::EndTurn),
    });
    turn
}

/// A loop on one line with no newline in it is stopped, and the saved reply
/// ends where the loop began.
#[tokio::test]
async fn a_loop_on_one_unbroken_line_is_stopped() {
    let run = run(vec![streamed_in(UNBROKEN, 20)]).await;
    let RunEnd::Output(answer) = &run.result.end else {
        panic!("the reply is the answer: {:?}", run.result.end);
    };
    assert_eq!(answer.matches("The retry budget").count(), 1, "{answer}");
    let dropped = dropped(&run);
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    // What had streamed when it was stopped, less what is kept, is the loop;
    // the stream was not read to its end.
    let shown: usize = run
        .events
        .iter()
        .filter_map(|event| match event {
            RunEvent::TextDelta(piece) => Some(piece.len()),
            _ => None,
        })
        .sum();
    assert_eq!(dropped[0].1, shown - answer.len());
    assert!(shown < UNBROKEN.len(), "stopped before the end");
}

/// A loop of lines each too short to count alone is stopped.
#[tokio::test]
async fn a_loop_of_short_lines_is_stopped() {
    let run = run(vec![streamed_in(SHORT_LINES, 30)]).await;
    let RunEnd::Output(answer) = &run.result.end else {
        panic!("the reply is the answer: {:?}", run.result.end);
    };
    assert_eq!(answer.matches("Let me check the lockfile").count(), 1);
    assert_eq!(dropped(&run).len(), 1);
}

/// Copies that straddle a length-limit continuation are one loop: the reply
/// cut off at the limit holds two, the continuation begins with the third. The
/// run drops the continuation at its first piece; the carried text stays as it
/// was (two copies, as many as the rule allows), so every frontend, whatever
/// it holds of the first stream, cuts exactly what the continuation said.
#[tokio::test]
async fn a_loop_that_straddles_a_continuation_is_stopped_at_the_continuation() {
    let two = STRADDLE.find(COPY).expect("a copy") + 2 * COPY.len();
    let mut first = vec![StreamEvent::TextDelta(STRADDLE[..two].to_string())];
    first.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::MaxTokens),
    });
    // The continuation goes on for as long as the script allows.
    let mut second: Vec<StreamEvent> = (0..200)
        .map(|_| StreamEvent::TextDelta(COPY.to_string()))
        .collect();
    second.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::EndTurn),
    });
    let run = run(vec![first, second]).await;
    let RunEnd::Output(answer) = &run.result.end else {
        panic!("the reply is the answer: {:?}", run.result.end);
    };
    assert_eq!(answer.matches(COPY.trim_end()).count(), 2, "{answer}");
    assert!(answer.ends_with(COPY), "{answer}");
    assert_eq!(run.requests.len(), 2, "one continuation, no more");
    assert_eq!(
        streamed(&run),
        2,
        "the continuation was dropped on its first piece"
    );
    // What the continuation said is the loop to a frontend that holds it.
    let loop_bytes = COPY.len();
    assert_eq!(
        dropped(&run),
        [(
            loop_bytes / model::estimate::PROSE_BYTES_PER_TOKEN,
            loop_bytes
        )]
    );
}

/// A continuation that does not repeat what it continues is left alone.
#[tokio::test]
async fn a_continuation_that_says_something_new_is_untouched() {
    let two = STRADDLE.find(COPY).expect("a copy") + COPY.len();
    let first = vec![
        StreamEvent::TextDelta(STRADDLE[..two].to_string()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::MaxTokens),
        },
    ];
    let second = text_turn("A second paragraph, as long as the first, with something new in it.");
    let run = run(vec![first, second]).await;
    let RunEnd::Output(answer) = &run.result.end else {
        panic!("the reply is the answer: {:?}", run.result.end);
    };
    assert!(answer.contains("something new in it"), "{answer}");
    assert!(dropped(&run).is_empty());
}

/// The length limit falls in the middle of a copy, as it does: the third
/// copy's tail opens the continuation, which is dropped; the answer is the
/// carried text as it stood (it ends where the limit did).
#[tokio::test]
async fn a_loop_that_straddles_a_continuation_mid_copy_leaves_the_carried_text_as_it_was() {
    let two = STRADDLE.find(COPY).expect("a copy") + 2 * COPY.len();
    let cut_at = two + "Entries are evicted in".len();
    let first = vec![
        StreamEvent::TextDelta(STRADDLE[..cut_at].to_string()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::MaxTokens),
        },
    ];
    let tail = STRADDLE[cut_at..two + COPY.len()].to_string();
    let mut second = vec![StreamEvent::TextDelta(tail.clone())];
    second.extend((0..200).map(|_| StreamEvent::TextDelta(COPY.to_string())));
    second.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::EndTurn),
    });
    let run = run(vec![first, second]).await;
    let RunEnd::Output(answer) = &run.result.end else {
        panic!("the reply is the answer: {:?}", run.result.end);
    };
    assert_eq!(answer, &STRADDLE[..cut_at]);
    assert_eq!(
        dropped(&run),
        [(
            tail.len() / model::estimate::PROSE_BYTES_PER_TOKEN,
            tail.len()
        )]
    );
    assert_eq!(streamed(&run), 2, "dropped on its first piece");
}

/// A continuation dropped whole leaves the run an empty assistant message; when
/// the carried text then looks like a tool call that cannot be recovered, the
/// retry that asks for a real call backfills that message, so the request
/// that follows has no assistant turn without parts (some providers reject it).
#[tokio::test]
async fn a_continuation_dropped_whole_is_backfilled_before_the_malformed_call_retry() {
    let prior = format!("<invoke name=\"frobnicate\">\n\n{COPY}{COPY}");
    let first = vec![
        StreamEvent::TextDelta(prior.clone()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::MaxTokens),
        },
    ];
    let mut second: Vec<StreamEvent> = (0..200)
        .map(|_| StreamEvent::TextDelta(COPY.to_string()))
        .collect();
    second.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::EndTurn),
    });
    let run = run(vec![first, second, text_turn("All done.")]).await;
    assert_eq!(run.result.end, RunEnd::Output("All done.".into()));
    assert_eq!(dropped(&run).len(), 1, "the continuation was cut");
    assert_eq!(run.requests.len(), 3, "the retry for a real call was made");
    let retry = &run.requests[2].messages;
    let [.., dropped_reply, nudge] = retry.as_slice() else {
        panic!("the retry has history: {retry:?}");
    };
    assert_eq!(nudge.role, Role::User);
    assert_eq!(dropped_reply.role, Role::Assistant);
    assert!(
        !dropped_reply.parts.is_empty(),
        "an assistant turn with no parts is rejected by some providers: {retry:?}"
    );
}
