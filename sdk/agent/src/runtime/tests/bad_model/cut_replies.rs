//! A reply cut while a call was being written keeps the calls that arrived
//! whole and is never sent again as it was (#889). The real `read` and `bash`
//! run over a workspace; the model's streams are scripted events.
//!
//! The request-11 fixture is the 2026-12-08 session's: two whole calls and a
//! third the model was still writing when the server stopped it at the length
//! limit. Nothing here names a server: a length cut is a `Done` with
//! `MaxTokens`, a dropped connection a `Truncated` stream error.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::*;

/// The call the model was still writing when the reply was cut: a `bash`
/// whose argument is open and never closed.
fn half_written_bash(id: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::ToolCallStart {
            id: id.into(),
            name: "bash".into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: id.into(),
            fragment: r#"{"command":"grep -rn --include=*.rs -E \""#.into(),
        },
    ]
}

fn whole(id: &str, name: &str, args: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::ToolCallStart {
            id: id.into(),
            name: name.into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: id.into(),
            fragment: args.into(),
        },
        StreamEvent::ToolCallEnd { id: id.into() },
    ]
}

fn cut_at_the_limit() -> StreamEvent {
    StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::MaxTokens),
    }
}

/// Request 11 of the session: text, a whole `read`, a whole `bash`, a third
/// call half written, and the length limit.
fn request_11() -> Vec<StreamEvent> {
    let mut turn = vec![StreamEvent::TextDelta("Let me look.".into())];
    turn.extend(whole("r1", "read", &read_args("notes.md")));
    turn.extend(whole("b1", "bash", &bash_args("echo ran-marker")));
    turn.extend(half_written_bash("b2"));
    turn.push(cut_at_the_limit());
    turn
}

struct Run {
    result: AgentResult<String>,
    requests: Vec<CompletionRequest>,
    events: Vec<RunEvent<String>>,
}

async fn run(model: ScriptedModel) -> Run {
    let (dir, ctx) = workspace(&[
        ("notes.md", "alpha-marker\n"),
        ("other.md", "beta-marker\n"),
    ]);
    set_session_mode(&ctx, Mode::Bypass);
    let requests = model.requests.clone();
    let (tx, mut rx) = mpsc::channel(1024);
    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("what is in the notes?").events(tx))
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

fn call_ids(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .flat_map(|m| &m.parts)
        .filter_map(|part| match part {
            Part::ToolCall { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect()
}

fn result_ids(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .flat_map(|m| &m.parts)
        .filter_map(|part| match part {
            Part::ToolResult { call_id, .. } => Some(call_id.clone()),
            _ => None,
        })
        .collect()
}

fn cut_notes(events: &[RunEvent<String>]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match event {
            RunEvent::Nudged {
                kind: crate::NudgeKind::CallCut,
                text: Some(text),
                ..
            } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// The request-11 fixture: `read` and `bash` run, the half-written call gets
/// no result, the model is told, and the next request is not the one that was
/// cut.
#[tokio::test]
async fn a_length_cut_keeps_the_whole_calls_and_tells_the_model_about_the_rest() {
    let run = run(ScriptedModel::new(vec![
        request_11(),
        text_turn("notes.md says alpha-marker."),
    ]))
    .await;

    assert_eq!(
        run.result.end,
        RunEnd::Output("notes.md says alpha-marker.".into())
    );
    let results = tool_results(&run.result.new_messages);
    assert_eq!(results.len(), 2, "the read and the bash ran: {results:?}");
    assert!(results[0].contains("alpha-marker"), "{results:?}");
    assert!(results[1].contains("ran-marker"), "{results:?}");
    assert_eq!(
        call_ids(&run.result.new_messages),
        ["r1", "b1"],
        "the half-written call is not in the conversation"
    );
    assert_eq!(result_ids(&run.result.new_messages), ["r1", "b1"]);

    assert_eq!(run.requests.len(), 2, "no identical resend");
    assert_ne!(
        serde_json::to_value(&run.requests[1].messages).unwrap(),
        serde_json::to_value(&run.requests[0].messages).unwrap()
    );
    assert_eq!(
        cut_notes(&run.events),
        [
            "Your last reply was cut off at the length limit while it was writing a tool call, \
             and none of that call arrived. The calls before it ran: their results are above. \
             Make that call again if you still need it, and keep it short."
        ]
    );
    let last = run.requests[1].messages.last().expect("a message");
    assert_eq!(last.role, Role::User);
    assert!(
        last.text_content()
            .starts_with("<lulu_notice kind=\"call_cut\">\nYour last reply was cut off"),
        "the note is the last thing the model reads: {}",
        last.text_content()
    );

    // The trace keeps what the cut reply held, with the server's stop.
    let held = run
        .events
        .iter()
        .find_map(|event| match event {
            RunEvent::RequestEnd {
                n: 1,
                broke,
                ending,
                stop,
                ..
            } => Some((broke.clone(), *ending, stop.clone())),
            _ => None,
        })
        .expect("request 1 ended");
    let (broke, ending, stop) = held;
    assert_eq!(ending, RequestEnding::Answered);
    assert_eq!(stop, Some(StopReason::MaxTokens));
    let broke = broke.expect("the cut is kept");
    assert_eq!(broke.code.as_deref(), Some("length"));
    assert_eq!(broke.calls.len(), 3);
}

/// A reply cut again right after the note ends the turn incomplete, and what
/// ran stays.
#[tokio::test]
async fn two_cuts_in_a_row_end_the_turn_incomplete_with_the_results_kept() {
    let mut second = vec![StreamEvent::TextDelta("Then the other.".into())];
    second.extend(whole("r2", "read", &read_args("other.md")));
    second.extend(half_written_bash("b3"));
    second.push(cut_at_the_limit());
    let run = run(ScriptedModel::new(vec![request_11(), second])).await;

    assert_eq!(
        run.result.end,
        RunEnd::Incomplete(TurnIncomplete {
            reason: IncompleteReason::MaxTokens,
            promised: "bash".into(),
            recovery_spent: false,
        })
    );
    assert_eq!(run.requests.len(), 2, "no third request");
    let results = tool_results(&run.result.new_messages);
    assert_eq!(results.len(), 3, "all three whole calls ran: {results:?}");
    assert!(results[2].contains("beta-marker"), "{results:?}");
    assert_eq!(call_ids(&run.result.new_messages), ["r1", "b1", "r2"]);
    assert_eq!(result_ids(&run.result.new_messages), ["r1", "b1", "r2"]);
    assert_eq!(cut_notes(&run.events).len(), 1, "told after the first only");
}

/// A request that ends uncut between two cuts clears the count: the second cut
/// is a first again.
#[tokio::test]
async fn a_reply_that_ends_well_between_two_cuts_clears_the_count() {
    let mut third = vec![];
    third.extend(whole("r3", "read", &read_args("other.md")));
    third.extend(half_written_bash("b4"));
    third.push(cut_at_the_limit());
    let run = run(ScriptedModel::new(vec![
        request_11(),
        call_turn("b9", "bash", &bash_args("echo between")),
        third,
        text_turn("all done"),
    ]))
    .await;
    assert_eq!(run.result.end, RunEnd::Output("all done".into()));
    assert_eq!(cut_notes(&run.events).len(), 2);
}

/// A cut with nothing whole in it runs nothing, records the reply without the
/// call, and says so.
#[tokio::test]
async fn a_length_cut_with_no_whole_call_runs_nothing_and_says_so() {
    let mut turn = vec![StreamEvent::TextDelta("I will search.".into())];
    turn.extend(half_written_bash("b1"));
    turn.push(cut_at_the_limit());
    let run = run(ScriptedModel::new(vec![turn, text_turn("fine")])).await;
    assert_eq!(run.result.end, RunEnd::Output("fine".into()));
    assert!(tool_results(&run.result.new_messages).is_empty());
    assert!(call_ids(&run.result.new_messages).is_empty());
    assert_eq!(
        cut_notes(&run.events),
        [
            "Your last reply was cut off at the length limit while it was writing a tool call, \
             and none of that call arrived. Nothing ran. Make that call again if you still \
             need it, and keep it short."
        ]
    );
    assert_eq!(run.requests.len(), 2);
}

/// A call to a tool the run does not have, or whose arguments the tool does
/// not accept, did not arrive whole however well its JSON parses.
#[tokio::test]
async fn a_call_that_parses_but_is_not_a_real_call_is_not_kept() {
    let mut turn = vec![];
    turn.extend(whole("x1", "frobnicate", "{}"));
    turn.extend(whole("r1", "read", r#"{"path": ["not", "a", "path"]}"#));
    turn.extend(whole("r2", "read", &read_args("notes.md")));
    turn.push(cut_at_the_limit());
    let run = run(ScriptedModel::new(vec![turn, text_turn("fine")])).await;
    assert_eq!(run.result.end, RunEnd::Output("fine".into()));
    assert_eq!(call_ids(&run.result.new_messages), ["r2"]);
    assert_eq!(tool_results(&run.result.new_messages).len(), 1);
}

/// A connection that dropped with no call whole is sent again, once, as it
/// was: nothing in the request made it drop.
#[tokio::test]
async fn a_dropped_stream_with_no_whole_call_is_sent_again_once() {
    let mut turn = vec![StreamEvent::TextDelta("Let me read.".into())];
    turn.extend(half_written_bash("b1"));
    let run =
        run(ScriptedModel::new(vec![turn, text_turn("It says alpha-marker.")]).truncating(&[0]))
            .await;
    assert_eq!(
        run.result.end,
        RunEnd::Output("It says alpha-marker.".into())
    );
    assert_eq!(run.requests.len(), 2);
    assert_eq!(
        serde_json::to_value(&run.requests[1].messages).unwrap(),
        serde_json::to_value(&run.requests[0].messages).unwrap(),
        "the same request"
    );
    assert!(cut_notes(&run.events).is_empty(), "nothing was said");
}

/// So is a drop that came before any call at all (text only).
#[tokio::test]
async fn a_dropped_stream_with_only_text_is_sent_again_once() {
    let run = run(ScriptedModel::new(vec![
        vec![StreamEvent::TextDelta("Let me".into())],
        text_turn("Done."),
    ])
    .truncating(&[0]))
    .await;
    assert_eq!(run.result.end, RunEnd::Output("Done.".into()));
    assert_eq!(
        serde_json::to_value(&run.requests[1].messages).unwrap(),
        serde_json::to_value(&run.requests[0].messages).unwrap()
    );
}

/// A drop after a whole call keeps the call: it runs, and the next request
/// carries it and a note.
#[tokio::test]
async fn a_dropped_stream_with_a_whole_call_runs_it() {
    let mut turn = whole("r1", "read", &read_args("notes.md"));
    turn.extend(half_written_bash("b1"));
    let run = run(
        ScriptedModel::new(vec![turn, text_turn("alpha-marker, as it says.")]).truncating(&[0]),
    )
    .await;
    assert_eq!(
        run.result.end,
        RunEnd::Output("alpha-marker, as it says.".into())
    );
    assert_eq!(tool_results(&run.result.new_messages).len(), 1);
    assert_eq!(run.requests.len(), 2);
    assert_ne!(
        serde_json::to_value(&run.requests[1].messages).unwrap(),
        serde_json::to_value(&run.requests[0].messages).unwrap()
    );
    assert_eq!(
        cut_notes(&run.events),
        [
            "The connection broke while your last reply was being written, and the tool call \
             it was writing did not arrive. The calls before it ran: their results are above. \
             Make that call again if you still need it."
        ]
    );
}

/// A drop twice, each with a whole call, ends the turn incomplete as
/// `truncated`, the results kept.
#[tokio::test]
async fn two_drops_with_whole_calls_end_the_turn_incomplete() {
    let mut first = whole("r1", "read", &read_args("notes.md"));
    first.extend(half_written_bash("b1"));
    let mut second = whole("r2", "read", &read_args("other.md"));
    second.extend(half_written_bash("b2"));
    let run = run(ScriptedModel::new(vec![first, second]).truncating(&[0, 1])).await;
    assert_eq!(
        run.result.end,
        RunEnd::Incomplete(TurnIncomplete {
            reason: IncompleteReason::Truncated,
            promised: "bash".into(),
            recovery_spent: false,
        })
    );
    assert_eq!(tool_results(&run.result.new_messages).len(), 2);
}

/// The server's own broken-call error is read as before, whole call or not:
/// the request goes again, once.
#[tokio::test]
async fn a_broken_call_error_with_a_real_whole_call_is_still_sent_again() {
    let mut turn = vec![StreamEvent::TextDelta("Reading.".into())];
    turn.extend(whole("r1", "read", &read_args("notes.md")));
    let run = run(ScriptedModel::new(vec![turn, text_turn("alpha-marker")])
        .truncating(&[0])
        .truncating_with("invalid_tool_call", "the call did not parse"))
    .await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 2);
    assert_eq!(
        serde_json::to_value(&run.requests[1].messages).unwrap(),
        serde_json::to_value(&run.requests[0].messages).unwrap()
    );
    assert!(cut_notes(&run.events).is_empty());
}

/// Two cuts in a row of different kinds are not "the length limit twice": the
/// turn ends on the generic reason.
#[tokio::test]
async fn two_cuts_of_different_kinds_end_the_turn_as_cut_off() {
    // A length cut, then a connection that dropped with a whole call in it.
    let mut second = whole("r2", "read", &read_args("other.md"));
    second.extend(half_written_bash("b3"));
    let run = run(ScriptedModel::new(vec![request_11(), second]).truncating(&[1])).await;
    let RunEnd::Incomplete(ending) = &run.result.end else {
        panic!("incomplete: {:?}", run.result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::CutOff);
    assert_eq!(run.requests.len(), 2, "no third request");
    assert_eq!(call_ids(&run.result.new_messages), ["r1", "b1", "r2"]);
}

/// A request the server broke (its own broken-call error, sent again once) is
/// no request that ended uncut: it does not clear the count of cuts, so the
/// cut after it is the second.
#[tokio::test]
async fn a_broken_call_error_between_two_cuts_does_not_clear_the_count() {
    let run = run(ScriptedModel::new(vec![
        request_11(),
        half_written_bash("b2"),
        request_11(),
        text_turn("never asked for"),
    ])
    .truncating(&[1])
    .truncating_with(BROKEN_CALL.0, BROKEN_CALL.1))
    .await;
    let RunEnd::Incomplete(ending) = &run.result.end else {
        panic!("incomplete: {:?}", run.result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::MaxTokens);
    assert_eq!(run.requests.len(), 3, "cut, resent once, cut: and no more");
}
