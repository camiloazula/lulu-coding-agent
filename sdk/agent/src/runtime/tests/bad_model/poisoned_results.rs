//! Results a later step made wrong. A weak model copies an edit's `old_str`
//! from a read of a file it has since changed, re-reads a failure's whole
//! body on every request, and retries a failing edit with small variations
//! instead of reading the file again. Each is held by the run loop, not by a
//! prompt rule.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::*;

/// The tool result answering `call_id` in `messages`.
fn result_of(messages: &[Message], call_id: &str) -> String {
    messages
        .iter()
        .flat_map(|m| &m.parts)
        .find_map(|part| match part {
            Part::ToolResult {
                call_id: id,
                content,
            } if id == call_id => Some(content.to_string()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no result for {call_id}"))
}

fn edit_args(path: &str, old: &str, new: &str) -> String {
    serde_json::json!({ "path": path, "old_str": old, "new_str": new }).to_string()
}

const CUT_PREFIX: &str = r#"{"code":"error","summary":"#;

/// (a) Once an edit of a file lands, the read made before it is a stub that
/// names the file and the step that changed it, at once: the very next
/// request has no stale lines to copy an `old_str` from. The read made
/// after the edit is the file as it is, and stays whole.
#[tokio::test]
async fn a_read_of_a_file_the_turn_then_edited_is_superseded_at_once() {
    let (dir, ctx) = workspace(&[("a.txt", "alpha-old\nbeta\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("a.txt")),
        call_turn("e1", "edit", &edit_args("a.txt", "alpha-old", "alpha-new")),
        call_turn("r2", "read", &read_args("./a.txt")),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("rename alpha"))
        .await
        .expect("the run ends");

    let requests = requests.lock().unwrap().clone();
    let expected = "[superseded: a.txt changed after this read (step 2); read it again \
                    before quoting or editing it]";
    // The request right after the edit: the stale read is already a stub.
    let after_edit = result_of(&requests[2].messages, "r1");
    assert_eq!(after_edit, expected);
    assert!(result_of(&requests[2].messages, "e1").contains("EDITED a.txt"));
    // The read after the edit is the file as it now is.
    let fresh = result_of(&requests[3].messages, "r2");
    assert!(fresh.contains("alpha-new"), "{fresh}");
    assert_eq!(result_of(&result.new_messages, "r1"), expected);
    assert_eq!(result.end, RunEnd::Output("done".into()));
}

/// The tail never calls a file unchanged when the turn changed it: the file
/// is listed after its read, gone after the edit that superseded the read,
/// listed again after a new read, and a file the turn only wrote was never
/// read.
#[tokio::test]
async fn the_tail_does_not_call_an_edited_file_unchanged() {
    let (dir, ctx) = workspace(&[("a.txt", "alpha-old\nbeta\n"), ("b.txt", "gamma\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("a.txt")),
        call_turn("r2", "read", &read_args("b.txt")),
        call_turn("e1", "edit", &edit_args("a.txt", "alpha-old", "alpha-new")),
        call_turn("w1", "write", r#"{"path":"c.txt","content":"fresh\n"}"#),
        call_turn("r3", "read", &read_args("a.txt")),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("rename alpha"))
        .await
        .expect("the run ends");
    assert_eq!(result.end, RunEnd::Output("done".into()));

    let requests = requests.lock().unwrap().clone();
    let tails: Vec<String> = requests.iter().map(tail_of).collect();
    assert!(!tails[0].contains("unchanged since"), "{}", tails[0]);
    let line = |tail: &str| {
        tail.lines()
            .find(|line| line.starts_with("Files you read this turn, unchanged since: "))
            .map(|line| line.trim_start_matches("Files you read this turn, unchanged since: "))
            .map(str::to_string)
    };
    assert_eq!(line(&tails[1]).as_deref(), Some("a.txt"), "{}", tails[1]);
    assert_eq!(
        line(&tails[2]).as_deref(),
        Some("a.txt, b.txt"),
        "{}",
        tails[2]
    );
    // After the edit the stale read is a stub, and the tail agrees.
    assert_eq!(line(&tails[3]).as_deref(), Some("b.txt"), "{}", tails[3]);
    // A file only written was never read: it is not listed.
    assert_eq!(line(&tails[4]).as_deref(), Some("b.txt"), "{}", tails[4]);
    assert!(!tails[4].contains("c.txt"), "{}", tails[4]);
    // Read again after the change, it is listed again.
    assert_eq!(
        line(&tails[5]).as_deref(),
        Some("a.txt, b.txt"),
        "{}",
        tails[5]
    );
    assert!(
        !tails.iter().any(|tail| tail.contains("safe to cite")),
        "the old wording is gone"
    );
}

/// The tail does not call a file unchanged when the shell changed it either:
/// a `sed -i` or a redirect leaves the file the model read different, and a
/// deleted file cannot be cited. Both leave the line; the untouched file stays.
#[tokio::test]
async fn the_tail_does_not_call_a_file_unchanged_that_the_shell_changed() {
    let (dir, ctx) = workspace(&[
        ("a.txt", "alpha\n"),
        ("b.txt", "beta\n"),
        ("c.txt", "gamma\n"),
    ]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("a.txt")),
        call_turn("r2", "read", &read_args("b.txt")),
        call_turn("r3", "read", &read_args("c.txt")),
        call_turn("s1", "bash", r#"{"command":"echo more >> a.txt"}"#),
        call_turn("s2", "bash", r#"{"command":"rm b.txt"}"#),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("tidy"))
        .await
        .expect("the run ends");
    assert_eq!(result.end, RunEnd::Output("done".into()));

    let requests = requests.lock().unwrap().clone();
    let tails: Vec<String> = requests.iter().map(tail_of).collect();
    let listed = |tail: &str| {
        tail.lines()
            .find_map(|line| line.strip_prefix("Files you read this turn, unchanged since: "))
            .map(str::to_string)
    };
    assert_eq!(listed(&tails[3]).as_deref(), Some("a.txt, b.txt, c.txt"));
    // After the redirect, a.txt is not unchanged; the model's copy is old.
    assert_eq!(
        listed(&tails[4]).as_deref(),
        Some("b.txt, c.txt"),
        "{}",
        tails[4]
    );
    // After the removal, b.txt is gone from the list too.
    assert_eq!(listed(&tails[5]).as_deref(), Some("c.txt"), "{}", tails[5]);
}

/// One reply that makes every call of `calls` (`id`, tool, arguments) at once.
fn calls_turn(calls: &[(&str, &str, String)]) -> Vec<StreamEvent> {
    let mut frames = Vec::new();
    for (id, name, args) in calls {
        frames.push(StreamEvent::ToolCallStart {
            id: (*id).into(),
            name: (*name).into(),
        });
        frames.push(StreamEvent::ToolCallArgsDelta {
            id: (*id).into(),
            fragment: args.clone(),
        });
        frames.push(StreamEvent::ToolCallEnd { id: (*id).into() });
    }
    frames.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::ToolUse),
    });
    frames
}

/// The turn of [`shedding_takes_failures_before_older_reads`]: four files
/// read, then three more, then one reply of four edits of the first four
/// that all fail, each with a hint of long lines.
fn shedding_turns() -> Vec<Vec<StreamEvent>> {
    let mut turns: Vec<_> = (1..=4)
        .map(|n| call_turn(&format!("rf{n}"), "read", &read_args(&format!("f{n}.txt"))))
        .collect();
    turns.push(call_turn("r1", "read", &read_args("big.txt")));
    turns.push(call_turn("r2", "read", &read_args("m.txt")));
    turns.push(call_turn("r3", "read", &read_args("n.txt")));
    let edits: Vec<(String, String)> = (1..=4)
        .map(|n| {
            (
                format!("e{n}"),
                edit_args(&format!("f{n}.txt"), "probe_marker nowhere", "y"),
            )
        })
        .collect();
    let calls: Vec<(&str, &str, String)> = edits
        .iter()
        .map(|(id, args)| (id.as_str(), "edit", args.clone()))
        .collect();
    turns.push(calls_turn(&calls));
    turns.push(text_turn("done"));
    turns
}

/// (b) When the window is short, failures go before any body the model can
/// still use. Four failed edits' hints are what puts the last request over
/// the shedding threshold: they are cut to their code and summary, and every
/// read before them stays whole. Shedding the oldest first, as before, kept
/// the three newest results (three of the hints) and stubbed every read.
#[tokio::test]
async fn shedding_takes_failures_before_older_reads() {
    let mut big = String::new();
    for n in 1..=120 {
        writeln!(big, "big-marker line {n} of the first file").expect("a string");
    }
    let long_line = format!("probe_marker {}", "x".repeat(600));
    let long = format!("{long_line}\n{long_line}\n{long_line}\n");
    let mut files = vec![
        ("big.txt".to_string(), big),
        ("m.txt".to_string(), "m\n".to_string()),
        ("n.txt".to_string(), "n\n".to_string()),
    ];
    files.extend((1..=4).map(|n| (format!("f{n}.txt"), long.clone())));
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, body)| (name.as_str(), body.as_str()))
        .collect();

    // First with room for everything, to size the last request with its
    // failures whole and cut.
    let (dir, ctx) = workspace(&refs);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(shedding_turns()).with_context_window(1_000_000);
    let requests = model.requests.clone();
    runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("look around"))
        .await
        .expect("the run ends");
    let roomy = requests.lock().unwrap().last().expect("a request").clone();
    let whole = request::post_hook_request_tokens(&roomy.messages, &roomy.tools);
    let mut cut_messages = roomy.messages.clone();
    for part in cut_messages.iter_mut().flat_map(|m| &mut m.parts) {
        if let Part::ToolResult { content, .. } = part {
            if let Some(cut) = capabilities_core::error_essentials(content) {
                *content = cut.into();
            }
        }
    }
    let cut = request::post_hook_request_tokens(&cut_messages, &roomy.tools);
    assert!(whole > cut + 200, "the hints weigh: {whole} vs {cut}");
    // The smallest window whose shedding threshold lies between the two.
    let middle = cut + (whole - cut) / 2;
    let window = (1_000..1_000_000)
        .find(|w| capabilities_core::budget::WindowPlan::new(*w).soft_input >= middle)
        .expect("a window");
    assert!(capabilities_core::budget::WindowPlan::new(window).soft_input < whole);

    let (dir, ctx) = workspace(&refs);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(shedding_turns()).with_context_window(window);
    let requests = model.requests.clone();
    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("look around"))
        .await
        .expect("the run ends");
    assert_eq!(result.end, RunEnd::Output("done".into()));

    let last = requests.lock().unwrap().last().expect("a request").clone();
    for n in 1..=4 {
        let failure = result_of(&last.messages, &format!("e{n}"));
        assert!(failure.starts_with(CUT_PREFIX), "cut first: {failure}");
    }
    let oldest = result_of(&last.messages, "rf1");
    assert!(oldest.contains("probe_marker"), "kept whole: {oldest}");
    let big = result_of(&last.messages, "r1");
    assert!(big.contains("big-marker line 120"), "kept whole: {big}");
    // The turn's own copy keeps the newest failures whole: they are cut in
    // the request because the window is short, not because they were answered.
    assert!(
        result_of(&result.new_messages, "e4").contains("nearest lines"),
        "{:?}",
        result_of(&result.new_messages, "e4")
    );
}

/// (c) A failure the model has answered is cut to its code and summary: the
/// next request carries the newest failure whole (the model has not seen
/// it yet) and the older one without its detail.
#[tokio::test]
async fn an_answered_failure_is_cut_to_its_code_and_summary() {
    let (dir, ctx) = workspace(&[("a.txt", "alpha\n"), ("b.txt", "beta\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("a.txt")),
        call_turn("r2", "read", &read_args("b.txt")),
        call_turn("e1", "edit", &edit_args("a.txt", "alpha-missing", "x")),
        call_turn("e2", "edit", &edit_args("b.txt", "beta-missing", "x")),
        text_turn("both missed"),
    ]);
    let requests = model.requests.clone();

    runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("edit both"))
        .await
        .expect("the run ends");

    let requests = requests.lock().unwrap().clone();
    // The request after the first failure carries it whole.
    let first = result_of(&requests[3].messages, "e1");
    assert!(first.contains("old_str not found"), "{first}");
    // The next one carries it cut, and the newest failure whole.
    let answered = result_of(&requests[4].messages, "e1");
    let value: serde_json::Value = serde_json::from_str(&answered).expect("an envelope");
    assert_eq!(value["code"], "error");
    assert!(value["summary"].is_string(), "{answered}");
    assert_eq!(
        value.as_object().map(serde_json::Map::len),
        Some(2),
        "{answered}"
    );
    let newest = result_of(&requests[4].messages, "e2");
    assert!(newest.contains("old_str not found"), "{newest}");
}

/// (d) The retry guard: after two failed edits of a file with no read
/// between, the third is refused without running, and says to read the file
/// first; the read lifts it, and the next edit runs and lands.
#[tokio::test]
async fn a_third_failed_edit_waits_for_a_read() {
    let (dir, ctx) = workspace(&[("a.txt", "alpha\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("r0", "read", &read_args("a.txt")),
        call_turn("e1", "edit", &edit_args("a.txt", "alpah", "omega")),
        call_turn("e2", "edit", &edit_args("a.txt", "alhpa", "omega")),
        call_turn("e3", "edit", &edit_args("a.txt", "alpha", "omega")),
        call_turn("r1", "read", &read_args("a.txt")),
        call_turn("e4", "edit", &edit_args("a.txt", "alpha", "omega")),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("rename alpha"))
        .await
        .expect("the run ends");

    let refused = result_of(&result.new_messages, "e3");
    assert!(
        refused.contains("read a.txt before editing it again: your last two edits of it failed"),
        "{refused}"
    );
    assert!(result_of(&result.new_messages, "e4").contains("EDITED a.txt"));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "omega\n",
        "only the edit after the read ran"
    );
    assert_eq!(result.end, RunEnd::Output("done".into()));
}
