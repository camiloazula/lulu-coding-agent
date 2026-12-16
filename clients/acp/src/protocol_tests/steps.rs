//! How a step ends in the editor: its meta, its diff, its failure, held or clamped.

use super::*;

/// The step [`clamped_run`] runs: a command that succeeded, its output
/// clamped to a head and a tail.
fn clamped_bash_step() -> (&'static str, serde_json::Value, serde_json::Value) {
    (
        "bash",
        json!({ "command": "cargo build" }),
        json!({
            "code": "truncated",
            "summary": "exit=0: Compiling lulu",
            "data": {
                "exit": 0,
                "output": "Compiling lulu\n…[9000 chars omitted]…\nFinished",
                "truncated": true,
                "total_bytes": 90000,
            },
        }),
    )
}

/// The steps [`stepped`] runs: tool, arguments, result.
fn scripted_steps() -> [(&'static str, serde_json::Value, serde_json::Value); 3] {
    [
        (
            "read",
            json!({ "path": "a.rs" }),
            json!({ "code": "ok", "summary": "FILE a.rs", "data": { "lines": 3 } }),
        ),
        (
            "edit",
            json!({ "path": "a.rs" }),
            json!({
                "code": "ok",
                "summary": "EDITED a.rs",
                "data": { "path": "a.rs", "before": "let a = 1;\n", "after": "let a = 2;\n" },
            }),
        ),
        (
            "bash",
            json!({ "command": "cargo test" }),
            json!({
                "code": "error",
                "error": "exit 101",
                "data": { "exit": 101, "output": "one\ntwo\nthree\nfour\n" },
            }),
        ),
    ]
}

/// `steps` as calls `step_0`, `step_1` and on, each its start and its end, then
/// "Done.": settled steps, no approval asked.
fn stepped(steps: Vec<(&'static str, serde_json::Value, serde_json::Value)>) -> Turn {
    let mut turn = Turn::default();
    for (at, (tool, args, result)) in steps.into_iter().enumerate() {
        let call = Call::new(tool, args, &format!("step_{at}"));
        turn = turn.then(Turn::calls(&call.returning(&result.to_string())));
    }
    turn.then(Turn::says("Done.")).done()
}

/// The same `read` a second time, which the run held back: the guard's text
/// for the model, and the held marker on its end.
fn repeated_read() -> Call {
    let refusal = json!({
        "code": "error",
        "error": "repeated call: you already made this exact `read` \
                  call and nothing has changed since, so it was not \
                  run again.",
    });
    Call::new("read", json!({ "path": "a.rs" }), "step_0")
        .returning(&refusal.to_string())
        .held(agent::Held::Repeated)
}

/// A `bash` step whose output was clamped: its code is `truncated`, as the io
/// tools report it.
fn clamped_run() -> Turn {
    stepped(vec![clamped_bash_step()])
}

/// A step ends as the TUI's row does (§9.6, §9.7): a read titled with its
/// size and time, an edit carrying its diff (path made absolute against the
/// thread's folder), a failed run its last 3 lines of output.
#[tokio::test]
async fn a_step_ends_with_its_meta_its_diff_or_its_failure() {
    let (cwd, harness) = run(
        Script::new().on(
            "read, edit, then fail a run",
            stepped(scripted_steps().into()),
        ),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(PromptRequest::new(
                session_id,
                vec![ContentBlock::Text(TextContent::new(
                    "read, edit, then fail a run",
                ))],
            ))
            .block_task()
            .await?;
            Ok(harness.dir.0.clone())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let ends = call_ends(&client);
    assert_eq!(
        ends.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
        ["step_0", "step_1", "step_2"]
    );
    let read = &ends[0].1;
    let title = read.title.as_deref().unwrap();
    let time = title
        .strip_prefix("Read a.rs · 3 lines · ")
        .unwrap_or_else(|| panic!("the size, then the time: {title}"));
    // `12ms`, `1.2s` or `14s`: a number, then its unit.
    let number = time
        .strip_suffix("ms")
        .or_else(|| time.strip_suffix('s'))
        .unwrap_or_else(|| panic!("a time closes the meta: {title}"));
    assert!(number.parse::<f64>().is_ok(), "{title}");
    assert_eq!(shown(read), [Shown::Text("FILE a.rs".to_string())]);

    let edit = &ends[1].1;
    assert!(edit.title.as_deref().unwrap().starts_with("Edit a.rs · "));
    assert_eq!(
        shown(edit),
        [Shown::Diff(
            cwd.join("a.rs"),
            Some("let a = 1;\n".to_string()),
            "let a = 2;\n".to_string()
        )]
    );

    let run = &ends[2].1;
    assert!(
        run.title
            .as_deref()
            .unwrap()
            .starts_with("Run cargo test · exit 101 · "),
        "{:?}",
        run.title
    );
    assert_eq!(serde_json::to_value(run.status).unwrap(), json!("failed"));
    assert_eq!(shown(run), [Shown::Text("two\nthree\nfour".to_string())]);
}

/// A call the run held back (a guard refused to run it) is not a failed tool
/// in the editor: ACP has no such status, so it ends `completed`, its title
/// says `held by lulu`, and what it shows is lulu's notice for the user, not
/// the guard's text for the model.
#[tokio::test]
async fn a_held_call_ends_completed_with_lulus_notice() {
    let (_cwd, harness) = run(
        Script::new().on(
            "read the same file again",
            Turn::calls(&repeated_read())
                .then(Turn::says("Done."))
                .done(),
        ),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(PromptRequest::new(
                session_id,
                vec![ContentBlock::Text(TextContent::new(
                    "read the same file again",
                ))],
            ))
            .block_task()
            .await?;
            Ok(harness.dir.0.clone())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let ends = call_ends(&client);
    assert_eq!(ends.len(), 1, "{ends:?}");
    let held = &ends[0].1;
    assert_eq!(
        serde_json::to_value(held.status).unwrap(),
        json!("completed")
    );
    assert_eq!(held.title.as_deref(), Some("Read a.rs · held by lulu"));
    assert_eq!(
        shown(held),
        [Shown::Text(agent::Held::Repeated.notice().to_string())]
    );
    // Nothing ran, so there is no raw output to hand an editor.
    assert!(held.raw_output.is_none(), "{:?}", held.raw_output);
}

/// A held call whose end reaches ACP with no start before it is the same: no
/// failure, lulu's notice, and the guard's text is not handed over as raw
/// output.
#[tokio::test]
async fn a_held_end_with_no_start_has_no_raw_output() {
    let (_cwd, harness) = run(
        Script::new().on(
            "a held end with no start",
            Turn::ends(&repeated_read())
                .then(Turn::says("Done."))
                .done(),
        ),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(PromptRequest::new(
                session_id,
                vec![ContentBlock::Text(TextContent::new(
                    "a held end with no start",
                ))],
            ))
            .block_task()
            .await?;
            Ok(harness.dir.0.clone())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let ends = call_ends(&client);
    assert_eq!(ends.len(), 1, "{ends:?}");
    let held = &ends[0].1;
    assert_eq!(
        serde_json::to_value(held.status).unwrap(),
        json!("completed")
    );
    assert_eq!(
        shown(held),
        [Shown::Text(agent::Held::Repeated.notice().to_string())]
    );
    assert!(held.raw_output.is_none(), "{:?}", held.raw_output);
}

/// A `bash` step whose output was clamped (`truncated`) ends as a whole one
/// does: completed, titled with its exit, its text the result's summary. The
/// code is one meaning for every tool; ACP must not read it as a failure.
#[tokio::test]
async fn a_clamped_bash_step_ends_as_a_whole_one_does() {
    let (_cwd, harness) = run(
        Script::new().on("run a command with a clamped output", clamped_run()),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(PromptRequest::new(
                session_id,
                vec![ContentBlock::Text(TextContent::new(
                    "run a command with a clamped output",
                ))],
            ))
            .block_task()
            .await?;
            Ok(harness.dir.0.clone())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let ends = call_ends(&client);
    assert_eq!(ends.len(), 1, "{ends:?}");
    let run = &ends[0].1;
    assert_eq!(
        serde_json::to_value(run.status).unwrap(),
        json!("completed")
    );
    assert!(
        run.title
            .as_deref()
            .unwrap()
            .starts_with("Run cargo build · "),
        "{:?}",
        run.title
    );
    assert_eq!(
        shown(run),
        [Shown::Text("exit=0: Compiling lulu".to_string())]
    );
}

/// A replayed step ends as a live one does, with its size and no time: a
/// read titled `Read a.rs · 3 lines`, an edit with the same diff.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_replayed_step_ends_as_a_live_one() {
    let (cwd, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let cwd = harness.dir.0.clone();
            let mut calls = Vec::new();
            let mut results = Vec::new();
            for (at, (tool, args, result)) in scripted_steps().into_iter().take(2).enumerate() {
                calls.push(Part::ToolCall {
                    id: format!("call_{at}"),
                    name: tool.to_string(),
                    args,
                });
                results.push(Part::ToolResult {
                    call_id: format!("call_{at}"),
                    content: result.to_string().into(),
                });
            }
            let messages = vec![
                Message::user("change a"),
                Message::new(Role::Assistant, calls),
                Message::new(Role::User, results),
                Message::new(
                    Role::Assistant,
                    vec![Part::Text {
                        content: "Done.".into(),
                    }],
                ),
            ];
            let id = harness
                .store
                .reserve_session_id(&cwd)
                .await
                .map_err(|e| util::internal_error(e.to_string()))?;
            harness
                .store
                .save_transcript(&id, &messages, "openai:alpha", &cwd.to_string_lossy())
                .await
                .map_err(|e| util::internal_error(e.to_string()))?;
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            cx.send_request(LoadSessionRequest::new(id, cwd.clone()))
                .block_task()
                .await?;
            Ok(cwd)
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let ends = call_ends(&client);
    assert_eq!(ends.len(), 2, "{ends:?}");
    assert_eq!(ends[0].1.title.as_deref(), Some("Read a.rs · 3 lines"));
    assert_eq!(ends[1].1.title.as_deref(), Some("Edit a.rs"));
    assert_eq!(
        shown(&ends[1].1),
        [Shown::Diff(
            cwd.join("a.rs"),
            Some("let a = 1;\n".to_string()),
            "let a = 2;\n".to_string()
        )]
    );
}
