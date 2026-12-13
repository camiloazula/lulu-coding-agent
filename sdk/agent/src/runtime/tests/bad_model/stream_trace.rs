//! Bad-model tests of what a broken or re-sent stream leaves in the trace.

use super::*;

/// [`run_and_fold`] for a turn that ends incomplete.
async fn run_into_the_trace(model: ScriptedModel) -> (Vec<EndSaid>, crate::turn::Transcript) {
    let (end, ends, live) = run_and_fold(model).await;
    assert!(matches!(end, RunEnd::Incomplete(_)), "{end:?}");
    (ends, live)
}

/// A stream that breaks during a call leaves in the trace what it held, so
/// a reader can say whether the reply was whole (session-errors plan, fix 1):
/// the end of its text as well as its start, the call the server delivered,
/// the server's own error code and message, and its tokens as not reported
/// (never as a count of zero). Driven through the run, the forwarder, the
/// reducer and the trace record, as a session does.
#[tokio::test]
async fn a_broken_stream_leaves_its_tail_its_call_its_error_and_no_usage_in_the_trace() {
    use crate::turn::trace::Recorded;
    use crate::turn::Block;

    const CODE: &str = "invalid_tool_call";
    const WORDS: &str = "Model output contains an unrecoverable tool call.";
    let report: String = (0..80)
        .map(|n| {
            [
                "row ",
                &n.to_string(),
                ": what the report said before the break\n",
            ]
            .concat()
        })
        .collect();
    // A call to a tool the request offered: the server's error is real, so the
    // request goes again once and the turn ends incomplete.
    let model = ScriptedModel::new(vec![
        quoted_call_to(&report, "read"),
        quoted_call_to(&report, "read"),
    ])
    .truncating(&[0, 1])
    .truncating_with(CODE, WORDS);
    let (ends, live) = run_into_the_trace(model).await;

    assert_eq!(ends.len(), 2, "the request and its one re-send");
    for (ending, usage, usage_reported, broke) in &ends {
        assert_eq!(*ending, RequestEnding::Failed);
        assert_eq!(usage.input_tokens + usage.output_tokens, 0);
        assert!(!usage_reported, "the server sent no usage");
        let broke = broke.as_ref().expect("what the stream held");
        assert_eq!(broke.code.as_deref(), Some(CODE));
        assert_eq!(broke.message, WORDS);
        assert_eq!(broke.calls.len(), 1);
        assert_eq!(broke.calls[0].name, "read");
        assert_eq!(broke.calls[0].args, r#"{"KEY": "VALUE"}"#);
        assert_eq!(broke.calls[0].bytes, 16);
    }

    // As the session's trace record keeps the turn, and a reopened session
    // reads it.
    let recorded = Recorded::of(&live, &["r1"]);
    let mut back = crate::turn::Transcript::new();
    assert!(back.replay_recorded(
        "describe the project".into(),
        String::new(),
        "r1",
        &recorded
    ));
    let texts: Vec<String> = back
        .turn_view(0)
        .expect("the turn")
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Text { text } | Block::RejectedDraft { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        texts.len(),
        2,
        "the draft of the first stream and the second's text"
    );
    for text in &texts {
        assert!(text.starts_with("row 0:"), "{text}");
        assert!(
            text.trim_end()
                .ends_with("row 79: what the report said before the break"),
            "the end of the text is kept, not only its start: {text}"
        );
        assert!(text.contains("bytes not kept"), "{text}");
    }

    let trace = back.trace();
    for request in 0..2 {
        let facts = request_facts_of(&trace, request);
        assert_eq!(fact_of(&facts, "Error code"), CODE);
        assert_eq!(fact_of(&facts, "Error"), WORDS);
        assert_eq!(
            fact_of(&facts, "Calls delivered"),
            r#"read {"KEY": "VALUE"} · 16 bytes"#
        );
        assert_eq!(fact_of(&facts, "Tokens"), "not reported", "never `0`");
    }
    assert_eq!(trace.turns[0].unreported, 2);
}

/// What Anthropic sends before a stream breaks: `message_start` reports the
/// input and a zero output, and no `message_delta` follows. The input is a
/// count and the output is not: the trace says `not reported` for it, never
/// `0` as a count.
#[tokio::test]
async fn a_stream_that_broke_after_its_input_was_reported_has_no_output_count() {
    let script = || {
        let mut frames = vec![StreamEvent::UsageUpdate {
            input: 900,
            output: 0,
        }];
        frames.extend(quoted_call_turn("The report."));
        frames
    };
    let model = ScriptedModel::new(vec![script(), script()]).truncating(&[0, 1]);
    let (ends, live) = run_into_the_trace(model).await;

    assert_eq!(ends.len(), 2);
    for (_, usage, usage_reported, _) in &ends {
        assert!(usage_reported, "the input was reported");
        assert_eq!((usage.input_tokens, usage.output_tokens), (900, 0));
    }
    let trace = live.trace();
    for request in 0..2 {
        let facts = request_facts_of(&trace, request);
        assert_eq!(fact_of(&facts, "Tokens in"), "900");
        assert_eq!(fact_of(&facts, "Tokens out"), "not reported", "never `0`");
    }
    assert_eq!(trace.turns[0].unreported, 0, "their input was counted");
}

/// The re-send of a broken stream spends an iteration of the turn's cap, as
/// the server-overflow retry does (see `in_turn_compaction`): with a cap of
/// one, the re-send is a second iteration, which is past the cap: the model is
/// asked for its report there, and its reply is the report.
#[tokio::test]
async fn a_re_sent_request_spends_an_iteration_of_the_cap() {
    let model = ScriptedModel::new(vec![
        broken_call_turn("Let me read notes.md.", "r1", "read"),
        text_turn("I could not read notes.md."),
    ])
    .truncating(&[0]);
    let requests = model.requests.clone();
    let agent = Runner::<CapabilityContext, String>::builder()
        .model_arc(Arc::new(model))
        .system_prompt("sys")
        .capabilities(Vec::new())
        .max_iterations(1)
        .build()
        .expect("test agent has a model");

    let result = Arc::new(agent)
        .run_request(
            CapabilityContext::detached(),
            RunRequest::prompt("what is in notes.md?"),
        )
        .await
        .expect("the cap ends the turn incomplete, not in an error");

    assert!(
        matches!(
            &result.end,
            RunEnd::Incomplete(ending) if ending.reason == IncompleteReason::IterationCap
        ),
        "{:?}",
        result.end
    );
    assert_eq!(
        result
            .new_messages
            .last()
            .map(Message::text_content)
            .as_deref(),
        Some("I could not read notes.md.")
    );
    assert_eq!(
        requests.lock().unwrap().len(),
        2,
        "the re-send, then the report"
    );
}
