//! Guard-text tests of the loop shapes the refused streak ends, and after how many requests.

use super::*;

// ── The loop shapes: what ends a run, and after how many requests ────────

/// Run `agent` on `ctx` to its end, collecting the events.
async fn events_of(
    agent: Arc<Runner<CapabilityContext, String>>,
    ctx: CapabilityContext,
) -> Vec<RunEvent<String>> {
    let (mut rx, handle) = agent.run_stream(ctx, "go", vec![]);
    let mut events = Vec::new();
    while let Some(event) = rx.recv().await {
        events.push(event);
    }
    let _ = handle.await;
    events
}

/// Two reads alternated: each runs once and every one after is refused, so
/// the refused streak ends it: two requests that run, then three refused.
#[tokio::test]
async fn two_calls_alternated_end_by_the_refused_streak() {
    let (dir, ctx) = workspace(&[("a.md", "alpha\n"), ("b.md", "beta\n")]);
    let turns: Vec<_> = (0..20)
        .map(|i| {
            call_turn(
                &format!("r{i}"),
                "read",
                &read_args(if i % 2 == 0 { "a.md" } else { "b.md" }),
            )
        })
        .collect();
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    let events = events_of(runner(model, &dir), ctx).await;

    assert!(ended_by_the_refused_streak(&events));
    assert_eq!(requests.lock().unwrap().len(), 2 + 3 + REPORT_REQUEST);
}

/// A write of what the file holds and a read of it alternated: the write does
/// not change the workspace, so nothing is forgiven, and it ends as the
/// two reads do. The write runs once (`UNCHANGED`); five requests: the read,
/// the write, then three refused.
#[tokio::test]
async fn an_identical_write_and_a_read_alternated_end_by_the_refused_streak() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let turns: Vec<_> = (0..20)
        .map(|i| {
            if i % 2 == 0 {
                call_turn(&format!("r{i}"), "read", &read_args("notes.md"))
            } else {
                call_turn(
                    &format!("w{i}"),
                    "write",
                    &write_args("notes.md", "alpha\n"),
                )
            }
        })
        .collect();
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    let events = events_of(runner(model, &dir), ctx).await;

    assert!(ended_by_the_refused_streak(&events));
    assert_eq!(requests.lock().unwrap().len(), 2 + 3 + REPORT_REQUEST);
}

/// A search written to a scratch file and a read alternated: the redirect to
/// `/tmp` is not a change of the workspace, so the line is still the
/// inspection its programs make it and the repeat guard stands; it ends as the
/// plain loop does, after two requests that run and three refused.
#[tokio::test]
async fn a_redirect_to_a_scratch_file_and_a_read_alternated_end_by_the_refused_streak() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let scratch = format!("/tmp/lulu-guard-test-{}.txt", std::process::id());
    let search = bash_args(&format!("grep -rn alpha . > {scratch}"));
    let turns: Vec<_> = (0..20)
        .map(|i| {
            if i % 2 == 0 {
                call_turn(&format!("g{i}"), "bash", &search)
            } else {
                call_turn(&format!("r{i}"), "read", &read_args("notes.md"))
            }
        })
        .collect();
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    let events = events_of(runner(model, &dir), ctx).await;
    let _ = std::fs::remove_file(&scratch);

    assert!(ended_by_the_refused_streak(&events));
    assert_eq!(requests.lock().unwrap().len(), 2 + 3 + REPORT_REQUEST);
}

/// A line the code cannot say only reads (`ls && rm x`) is `Unknown`: it may
/// in fact change files, and the guards still treat it as the read it starts
/// as, so that a model that repeats it is bounded. It is told no hint, and a
/// listing after it is a repeat of the listing before it.
#[tokio::test]
async fn an_unknown_line_that_removes_a_file_is_still_treated_as_a_read() {
    let (dir, ctx) = workspace(&[("x", "x\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("l1", "bash", &bash_args("ls")),
        call_turn("rm", "bash", &bash_args("ls && rm x")),
        call_turn("l2", "bash", &bash_args("ls")),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("list, remove, list"))
        .await
        .expect("the run ends");

    assert!(!dir.path().join("x").exists(), "it did remove the file");
    let second_listing = result_of(&result.new_messages, "l2");
    assert!(repeated(&second_listing), "{second_listing}");
    assert!(!result_of(&result.new_messages, "rm").contains("inspection_hint"));
}

/// The ordinary look-around lines the strict rule does not know to only read
/// (`xargs`, `awk`, `||`, a command substitution) are `Unknown`, so they are
/// gathering calls the repeat guard counts: a model that sends one every turn
/// ends by the refused-call streak after four requests (one that runs, three
/// refused), and does not run to the iteration cap.
#[tokio::test]
async fn an_unknown_look_around_line_repeated_every_turn_ends_by_the_refused_streak() {
    for line in [
        "find . -name '*.txt' | xargs grep -n marker",
        "cat a.txt | awk '{print $1}'",
        "cat missing.txt 2>/dev/null || echo missing",
        "wc -l $(find . -name '*.txt')",
        "ls $(pwd)",
    ] {
        let (dir, ctx) = workspace(&[("a.txt", "marker one\n")]);
        set_session_mode(&ctx, Mode::Bypass);
        let turns: Vec<_> = (0..20)
            .map(|i| call_turn(&format!("b{i}"), "bash", &bash_args(line)))
            .collect();
        let model = ScriptedModel::new(turns);
        let requests = model.requests.clone();

        let events = events_of(runner(model, &dir), ctx).await;

        assert!(ended_by_the_refused_streak(&events), "{line}");
        assert_eq!(
            requests.lock().unwrap().len(),
            1 + 3 + REPORT_REQUEST,
            "{line}"
        );
    }
}

/// The same line with a result too large for the window: shed, it is run once
/// more, and shed again it is refused, as for any call: five requests.
#[tokio::test]
async fn a_large_unknown_line_shed_and_rerun_ends_after_one_free_rerun() {
    let mut body = String::new();
    for i in 0..3_000 {
        let _ = writeln!(body, "marker line {i}");
    }
    let (dir, ctx) = workspace(&[("big.txt", body.as_str())]);
    set_session_mode(&ctx, Mode::Bypass);
    let line = "find . -name 'big.txt' | xargs cat";
    let turns: Vec<_> = (0..20)
        .map(|i| call_turn(&format!("b{i}"), "bash", &bash_args(line)))
        .collect();
    let cut: Vec<(u32, f64)> = (1..20).map(|call| (call, 0.3)).collect();
    let model = ScriptedModel::new(turns).reporting(&[&[(0, 1.0)], cut.as_slice()].concat());
    let requests = model.requests.clone();

    let events = events_of(runner(model, &dir), ctx).await;

    assert!(ended_by_the_refused_streak(&events));
    assert_eq!(requests.lock().unwrap().len(), REREAD_REQUESTS);
    let results: Vec<String> = events
        .iter()
        .filter_map(|event| match event {
            RunEvent::ToolEnd { result, .. } => Some(result.clone()),
            _ => None,
        })
        .collect();
    assert!(
        results[0].contains("marker line 0"),
        "{}",
        &results[0][..80]
    );
    assert!(results[1].contains("marker line 0"), "the free re-run");
    assert!(results[2..].iter().all(|body| repeated(body)));
}

/// A workspace that lives in a scratch folder is still the workspace: a
/// program written to its absolute path with a heredoc is a file written
/// there (`WritesFile`), not a scratch write. Rewritten, the same run line
/// executes again, as it does when the path is relative.
#[tokio::test]
async fn a_heredoc_to_an_absolute_path_in_a_workspace_under_the_temp_folder_is_a_write() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let target = dir.path().join("prog.sh");
    let first = format!(
        "cat > {} << 'EOF'\necho first\nexit 3\nEOF",
        target.display()
    );
    let second = format!("cat > {} << 'EOF'\necho second\nEOF", target.display());
    let run = format!("sh {}", target.display());
    let model = ScriptedModel::new(vec![
        call_turn("w1", "bash", &bash_args(&first)),
        call_turn("p1", "bash", &bash_args(&run)),
        call_turn("w2", "bash", &bash_args(&second)),
        call_turn("p2", "bash", &bash_args(&run)),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("write, run, fix, run"))
        .await
        .expect("the run ends");

    let second_run = result_of(&result.new_messages, "p2");
    assert!(second_run.contains("second"), "{second_run}");
    assert!(!repeated(&second_run));
}

/// Two spellings of one call, with the keys in another order, are one call:
/// one count, so the second is refused as a repeat.
#[tokio::test]
async fn the_order_of_an_arguments_keys_does_not_make_a_new_call() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha\nbeta\n")]);
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", r#"{"path":"notes.md","start_line":1}"#),
        call_turn("r2", "read", r#"{"start_line":1,"path":"notes.md"}"#),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("read it twice"))
        .await
        .expect("the run ends");

    assert!(result_of(&result.new_messages, "r1").contains("alpha"));
    assert!(repeated(&result_of(&result.new_messages, "r2")));
}
