//! Guard-text tests: tool lists, the work ledger's header, and what counts toward the streak limit.

use super::*;

/// The tool names a request advertised, as a message to the model lists them.
fn advertised(request: &CompletionRequest) -> String {
    request
        .tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

// ── E: lists of tools name what can be called now ────────────────────────

/// A call to a tool that does not exist is answered with the tools of the
/// request it answered: once reading has stopped they do not include the
/// ones the request no longer offers.
#[tokio::test]
async fn an_unknown_tool_lists_the_tools_the_request_advertised() {
    let (dir, ctx) = seen_workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let stop = NO_PROGRESS_STOP as usize;
    let mut turns = stuck_turns("read", stop);
    turns.push(call_turn("u1", "frobnicate", "{}"));
    turns.push(text_turn("done"));
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("read everything"))
        .await
        .expect("the run ends");

    let requests = requests.lock().unwrap().clone();
    let listed = advertised(&requests[stop + 1]);
    assert!(!listed.split(", ").any(|name| name == "read"), "{listed}");
    assert!(listed.contains("bash"), "{listed}");
    assert_eq!(
        result_of(&result.new_messages, "u1"),
        serde_json::json!({
            "code": "error",
            "error": format!(
                "unknown tool: frobnicate. Call a tool by its exact name, or answer if you \
                 already have enough. The tools you can call now: {listed}."
            )
        })
        .to_string()
    );
}

/// A reply that is a tool call written as text, which cannot be recovered, is
/// sent back naming the tools the request offered.
#[tokio::test]
async fn a_tool_call_written_as_text_is_sent_back_with_the_advertised_tools() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let model = ScriptedModel::new(vec![
        text_turn("<tool_call>{\"name\":\"frobnicate\",\"arguments\":{}}</tool_call>"),
        text_turn("It says alpha-marker."),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("what is in notes.md?"))
        .await
        .expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("It says alpha-marker.".into()));
    let requests = requests.lock().unwrap().clone();
    let listed = advertised(&requests[0]);
    assert_eq!(
        requests[1]
            .messages
            .last()
            .expect("a message")
            .text_content(),
        notice(
            crate::NudgeKind::MalformedCall,
            &format!(
                "Your last message looks like a tool call written as text, so nothing ran. \
                 Make it as a real tool call, with one of these tools: {listed}."
            )
        )
    );
    assert_eq!(requests[1].tool_choice, ToolChoice::Required);
}

// ── G: the work ledger's header ──────────────────────────────────────────

#[tokio::test]
async fn the_work_ledger_says_a_repeat_returns_the_same_result() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("notes.md")),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();

    runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("read notes.md"))
        .await
        .expect("the run ends");

    let requests = requests.lock().unwrap();
    let ledger = requests[1]
        .messages
        .iter()
        .map(Message::text_content)
        .find(|text| text.contains("Already done this run"))
        .expect("the ledger");
    assert!(
        ledger.contains(
            "Already done this run (a repeat returns the same result):\n\
             - read({\"path\":\"notes.md\"}) -> FILE notes.md (lines 1-1 of 1)"
        ),
        "{ledger}"
    );
    assert!(!ledger.contains("do NOT repeat"), "{ledger}");
}

/// A miss and an empty search are calls with nothing new, though only the
/// run can tell: a streak of them at the limit refuses a read of lines
/// already returned.
#[tokio::test]
async fn misses_and_empty_searches_count_toward_the_limit() {
    let (dir, ctx) = seen_workspace(&[]);
    let mut turns = vec![first_look("read")];
    turns.extend(
        (0..5).map(|i| call_turn(&format!("x{i}"), "read", &read_args(&format!("gone{i}.rs")))),
    );
    turns.extend((0..3).map(|i| {
        let args = serde_json::json!({ "pattern": format!("no-such-text-{i}") });
        call_turn(&format!("s{i}"), "text_search", &args.to_string())
    }));
    turns.push(reread("read", 0));
    turns.push(text_turn("done"));

    let result = runner(ScriptedModel::new(turns), &dir)
        .run_request(ctx, RunRequest::prompt("find the thing"))
        .await
        .expect("the run ends");

    assert!(result_of(&result.new_messages, "x0").contains("not found"));
    let refused = result_of(&result.new_messages, "rr0");
    assert!(refused.contains(&no_progress_refusal(8)), "{refused}");
}

/// A new file ends the streak: the same eight calls with nothing new, a read
/// of a file not read before, and the reread runs.
#[tokio::test]
async fn a_new_file_ends_the_no_progress_streak() {
    let (dir, ctx) = seen_workspace(&[("other.md", "something new\n")]);
    let mut turns = vec![first_look("read")];
    turns.extend(
        (0..5).map(|i| call_turn(&format!("x{i}"), "read", &read_args(&format!("gone{i}.rs")))),
    );
    turns.extend((0..3).map(|i| {
        let args = serde_json::json!({ "pattern": format!("no-such-text-{i}") });
        call_turn(&format!("s{i}"), "text_search", &args.to_string())
    }));
    turns.push(call_turn("new", "read", &read_args("other.md")));
    turns.push(reread("read", 0));
    turns.push(text_turn("done"));

    let result = runner(ScriptedModel::new(turns), &dir)
        .run_request(ctx, RunRequest::prompt("find the thing"))
        .await
        .expect("the run ends");

    assert!(result_of(&result.new_messages, "new").contains("something new"));
    let again = result_of(&result.new_messages, "rr0");
    assert!(again.contains("line-15"), "{again}");
}
