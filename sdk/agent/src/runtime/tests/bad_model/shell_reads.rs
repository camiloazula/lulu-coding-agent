//! A weak model reads files through `bash` (`sed -n '270,340p' f`, `cat f`)
//! in spite of the tool descriptions. A line that only reads one file is run
//! as the `read` of it, so the gate, the journal and the grounding ledger see
//! a read of those lines (`capabilities_core::shell_read`). Each test plays
//! that through the real run loop and the real io tools.

use super::*;
use capabilities_core::SessionLayout;

/// The calls that started, as `(tool, arguments)`, and the results the model
/// was sent.
async fn run_and_see(
    runner: Arc<Runner<CapabilityContext, String>>,
    ctx: CapabilityContext,
    requests: &Arc<Mutex<Vec<CompletionRequest>>>,
) -> (Vec<(String, serde_json::Value)>, Vec<serde_json::Value>) {
    let (mut rx, handle) = runner.run_stream(ctx, "look at the file", vec![]);
    let mut starts = Vec::new();
    while let Some(event) = rx.recv().await {
        if let RunEvent::ToolStart { name, args, .. } = event {
            starts.push((name, args));
        }
    }
    handle.await.expect("joins").expect("the run ends");
    let requests = requests.lock().unwrap();
    let results = results_as_sent(&requests)
        .iter()
        .map(|result| serde_json::from_str(result).expect("a tool result"))
        .collect();
    (starts, results)
}

/// A workspace (journaled) holding `big.txt`, four hundred numbered lines.
fn long_file_workspace(session: &str) -> (tempfile::TempDir, CapabilityContext, SessionLayout) {
    let (dir, ctx, layout) = journaled_workspace(session);
    std::fs::write(dir.path().join("big.txt"), numbered_lines("", 400)).expect("a long file");
    (dir, ctx, layout)
}

#[tokio::test]
async fn a_sed_range_through_bash_runs_as_a_read() {
    let (dir, ctx, layout) = long_file_workspace("20261207-shell-read");
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &bash_args("sed -n '10,12p' big.txt")),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();

    let (starts, results) = run_and_see(runner(model, &dir), ctx, &requests).await;

    // What the frontend shows and the gate judges is a read of those lines.
    assert_eq!(starts.len(), 1, "{starts:?}");
    assert_eq!(starts[0].0, "read");
    assert_eq!(
        starts[0].1,
        serde_json::json!({ "path": "big.txt", "start_line": 10, "end_line": 12 })
    );
    // What the model reads is the read's result, with the note.
    assert_eq!(results.len(), 1, "{results:?}");
    assert_eq!(results[0]["code"], "ok", "{}", results[0]);
    assert_eq!(
        results[0]["data"]["excerpt"],
        "10: line-10\n11: line-11\n12: line-12"
    );
    let note = results[0]["note"].as_str().expect("a note");
    assert!(
        note.contains("served by `read`") && note.contains("`start_line`/`end_line`"),
        "{note}"
    );
    // The journal has a read of the file, with the lines.
    let events = history::read_events_nofollow(dir.path(), &layout).expect("journal reads");
    let completed: Vec<_> = events
        .iter()
        .filter(|event| event.kind == history::HistoryKind::ToolCompleted)
        .collect();
    assert_eq!(completed.len(), 1, "{events:?}");
    assert_eq!(completed[0].tool.as_deref(), Some("read"));
    assert_eq!(completed[0].path.as_deref(), Some("big.txt"));
    let coverage = completed[0].coverage.as_ref().expect("coverage");
    assert_eq!(
        (coverage.ranges.clone(), coverage.total),
        (vec![(10, 12)], 400)
    );
    let state = history::task_state_from_events(&events, &layout);
    assert_eq!(state.inspected_files, ["big.txt"]);
}

#[tokio::test]
async fn a_cat_of_a_long_file_is_the_reads_excerpt() {
    let (dir, ctx, _) = long_file_workspace("20261207-shell-cat");
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &bash_args("cat big.txt")),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();

    let (starts, results) = run_and_see(runner(model, &dir), ctx, &requests).await;

    assert_eq!(starts[0].0, "read");
    let excerpt = results[0]["data"]["excerpt"].as_str().expect("an excerpt");
    assert!(excerpt.contains("lines elided"), "{excerpt}");
    assert!(excerpt.contains("line-400"), "{excerpt}");
    assert!(!excerpt.contains("line-200"), "{excerpt}");
}

/// A file `read` does not serve as a read stays a shell line: one outside the
/// workspace, a link, a folder, and one `read` would not return whole.
#[tokio::test]
async fn a_read_beyond_the_workspace_a_symlink_and_an_oversize_file_stay_in_bash() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let outside = tempfile::tempdir().expect("a folder beyond the workspace");
    std::fs::write(outside.path().join("far.txt"), "far-marker\n").expect("outside file");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("notes.md", dir.path().join("link.md")).expect("a link");
        std::os::unix::fs::symlink(outside.path(), dir.path().join("exit")).expect("a way out");
    }
    std::fs::create_dir(dir.path().join("src")).expect("a folder");
    std::fs::write(
        dir.path().join("huge.txt"),
        "x".repeat(capabilities_core::shell_read::MAX_UNRANGED_READ_BYTES as usize + 1),
    )
    .expect("an oversize file");
    let far = outside.path().join("far.txt");
    let mut lines = vec![
        format!("cat {}", far.display()),
        "cat src".to_string(),
        "cat huge.txt | head -c 5".to_string(),
        "cat huge.txt".to_string(),
        "cat missing.txt".to_string(),
    ];
    if cfg!(unix) {
        lines.push("cat link.md".to_string());
        lines.push("cat exit/far.txt".to_string());
    }
    let mut turns: Vec<_> = lines
        .iter()
        .enumerate()
        .map(|(i, line)| call_turn(&format!("b{i}"), "bash", &bash_args(line)))
        .collect();
    turns.push(text_turn("done"));
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    let (starts, _) = run_and_see(runner(model, &dir), ctx, &requests).await;

    let tools: Vec<&str> = starts.iter().map(|(tool, _)| tool.as_str()).collect();
    assert_eq!(tools, vec!["bash"; lines.len()], "{starts:?}");
}

#[tokio::test]
async fn a_background_line_stays_in_bash() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let args = serde_json::json!({ "command": "cat notes.md", "background": true }).to_string();
    let model = ScriptedModel::new(vec![call_turn("b1", "bash", &args), text_turn("done")]);
    let requests = model.requests.clone();

    let (starts, _) = run_and_see(runner(model, &dir), ctx, &requests).await;

    assert_eq!(starts[0].0, "bash", "{starts:?}");
}

/// With no `read` tool registered nothing can serve the line.
#[tokio::test]
async fn without_a_read_tool_nothing_is_rerouted() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let io = LocalIo::with_workspace(vec![dir.path().to_path_buf()])
        .expect("a workspace root")
        .without_sandbox();
    let mut builder = Runner::<CapabilityContext, String>::builder()
        .model_arc(Arc::new(ScriptedModel::new(vec![
            call_turn("b1", "bash", &bash_args("cat notes.md")),
            text_turn("done"),
        ])))
        .system_prompt("sys");
    for tool in io
        .tools()
        .into_iter()
        .filter(|tool| tool.def.name != "read")
    {
        builder = builder.tool(tool);
    }
    let runner = Arc::new(
        builder
            .capabilities(vec![
                Arc::new(io) as Arc<dyn Capability>,
                Arc::new(PermissionCapability::default()),
            ])
            .build()
            .expect("an agent"),
    );

    let (mut rx, handle) = runner.run_stream(ctx, "look", vec![]);
    let mut starts = Vec::new();
    while let Some(event) = rx.recv().await {
        if let RunEvent::ToolStart { name, .. } = event {
            starts.push(name);
        }
    }
    handle.await.expect("joins").expect("the run ends");
    assert_eq!(starts, ["bash"]);
}

/// A key file inside the workspace runs unasked through `bash` in the manual
/// mode and through `read`: the guard's list of secrets is places under the
/// home folder. The rerouted line is judged as the `read` it is, so nothing
/// about it changes, and a key under the home folder is never rerouted (it is
/// beyond the workspace) and is still asked about.
#[tokio::test]
async fn a_rerouted_read_is_judged_as_a_read_is() {
    let (dir, ctx) = workspace(&[("id_ed25519", "key-marker\n")]);
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &bash_args("cat id_ed25519")),
        call_turn("b2", "bash", &bash_args("cat ~/.ssh/id_ed25519")),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run(ctx, "show the keys", &[])
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), 1, "only the first ran: {results:?}");
    assert!(results[0].contains("key-marker"), "{}", results[0]);
    let RunEnd::Deferred(calls) = &result.end else {
        panic!("the key under the home folder asks: {:?}", result.end);
    };
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].tool_name, "bash", "beyond the workspace it stays");
}
