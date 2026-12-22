//! A weak model reads files through `bash` (`sed -n '270,340p' f`, `cat f`)
//! in spite of the tool descriptions. A line that only reads one file is run
//! as the `read` of it, so the gate, the journal and the grounding ledger see
//! a read of those lines (`capabilities_core::shell_read`). Each test plays
//! that through the real run loop and the real io tools.

use super::*;
use crate::CallDecision;
use capabilities_core::{RequestHooks, SessionLayout, ToolGates};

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

/// A line that only reads a file in the workspace is the `read` of it (the
/// first call starts as `read` and returns its result with the note). One
/// beyond the workspace is not: it stays the `bash` line the model wrote, and
/// the gate judges it as it always did (a read-only line runs unasked in the
/// manual mode). That a rerouted call goes through the gates as a `read` is
/// the next tests' ground: a gate that asks about every `read` defers it.
#[tokio::test]
async fn a_rerouted_read_is_the_read_tool_and_a_read_beyond_the_workspace_is_not() {
    let (dir, ctx) = workspace(&[("id_ed25519", "key-marker\n")]);
    let outside = tempfile::tempdir().expect("a folder beyond the workspace");
    let far = outside.path().join("id_ed25519");
    std::fs::write(&far, "far-key-marker\n").expect("a key beyond the workspace");
    // On Windows a bash line spells a path with `/` (`\` is an escape there),
    // and as the disk names it: the temp folder of a runner is given by a
    // short `RUNNER~1` name, which the guard, reading letters, cannot place
    // in the temp folder, so the gate would ask.
    let far = if cfg!(windows) {
        capabilities_core::guard_paths::canonical(&far)
            .display()
            .to_string()
            .replace('\\', "/")
    } else {
        far.display().to_string()
    };
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &bash_args("cat id_ed25519")),
        call_turn("b2", "bash", &bash_args(&format!("cat {far}"))),
        text_turn("done"),
    ]);

    let (tx, mut rx) = mpsc::channel(64);
    let (result, events) = reading_events(
        runner(model, &dir).run_request(ctx, RunRequest::prompt("show the keys").events(tx)),
        &mut rx,
    )
    .await;
    let result = result.expect("the run ends");
    let mut starts = Vec::new();
    for event in events {
        if let RunEvent::ToolStart { name, .. } = event {
            starts.push(name);
        }
    }

    // The first call was rerouted, and ran as a read does.
    assert_eq!(starts, ["read", "bash"], "{starts:?}");
    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), 2, "{results:?}");
    assert!(results[0].contains("served by `read`"), "{}", results[0]);
    assert!(results[0].contains("key-marker"), "{}", results[0]);
    // The second is a shell line beyond the workspace: it stays one.
    assert!(results[1].contains("\"exit\":0"), "{}", results[1]);
    assert!(results[1].contains("far-key-marker"), "{}", results[1]);
    assert!(!results[1].contains("served by"), "{}", results[1]);
}

/// A capability with a tool hook for `bash` lines that `read` does not meet
/// (a plugin's `matcher: "bash"`): the harness leaves the call as made.
struct GuardsBashLines;

impl Capability for GuardsBashLines {
    fn name(&self) -> &'static str {
        "guards-bash-lines"
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            gates: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl ToolGates for GuardsBashLines {
    async fn tool_hooks_skip(&self, _ctx: &CapabilityContext, from: &str, to: &str) -> bool {
        from == "bash" && to != "bash"
    }
}

/// A capability that takes `read` off the tools a request offers, as a
/// plugin's `drop_tools` does.
struct DropsRead;

impl Capability for DropsRead {
    fn name(&self) -> &'static str {
        "drops-read"
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            request: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl RequestHooks for DropsRead {
    async fn before_request(&self, _ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        edit.tool_defs.retain(|tool| tool.name != "read");
    }
}

/// A hook that guards `bash` would not see the `read`, and a `read` the
/// request did not offer is not one the model can call: either way the line
/// stays the shell line the model wrote.
#[tokio::test]
async fn a_guarded_bash_line_and_a_dropped_read_keep_the_line_in_bash() {
    for (extra, why) in [
        (
            Arc::new(GuardsBashLines) as Arc<dyn Capability>,
            "a hook on bash",
        ),
        (Arc::new(DropsRead) as Arc<dyn Capability>, "read dropped"),
    ] {
        let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
        set_session_mode(&ctx, Mode::Bypass);
        let model = ScriptedModel::new(vec![
            call_turn("b1", "bash", &bash_args("cat notes.md")),
            text_turn("done"),
        ]);
        let requests = model.requests.clone();

        let (starts, results) =
            run_and_see(runner_with(model, &dir, vec![extra]), ctx, &requests).await;

        assert_eq!(starts[0].0, "bash", "{why}: {starts:?}");
        assert!(
            results[0].to_string().contains("alpha-marker"),
            "{why}: {}",
            results[0]
        );
        assert!(results[0]["note"].is_null(), "{why}: {}", results[0]);
    }
}

/// A file that is not text fails through `read`, so it is left to the shell;
/// so is a file the sandbox hides from a command (a credential folder), which
/// a workspace rooted at the home folder holds.
#[tokio::test]
async fn a_binary_file_and_a_credential_file_stay_in_bash() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    std::fs::write(dir.path().join("blob.bin"), [0xff_u8, 0xfe, 0x00, b'\n']).expect("a blob");
    std::fs::create_dir(dir.path().join(".ssh")).expect("a credential folder");
    std::fs::write(dir.path().join(".ssh/id_rsa"), "key-marker\n").expect("a key");
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &bash_args("cat blob.bin")),
        call_turn("b2", "bash", &bash_args("cat .ssh/id_rsa")),
        call_turn("b3", "bash", &bash_args("cat notes.md")),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();

    let (starts, _) = run_and_see(runner(model, &dir), ctx, &requests).await;

    let tools: Vec<&str> = starts.iter().map(|(tool, _)| tool.as_str()).collect();
    assert_eq!(tools, ["bash", "bash", "read"], "{starts:?}");
}

/// A bad model reads every file of a search through `find … -exec cat`. The
/// run loop leaves the line to `bash`, which runs the `find` alone: the paths
/// come back, no file body does, and the result says what was done.
#[tokio::test]
async fn find_exec_cat_through_the_loop_returns_the_listing_not_the_files() {
    let (dir, ctx) = workspace(&[("guard.rs", "SECRET-BODY\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn(
            "b1",
            "bash",
            &bash_args(r"find . -name 'guard.rs' -exec cat {} \;"),
        ),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();

    let (starts, results) = run_and_see(runner(model, &dir), ctx, &requests).await;

    assert_eq!(starts[0].0, "bash", "{starts:?}");
    assert_eq!(results.len(), 1, "{results:?}");
    let seen = results[0].to_string();
    assert!(seen.contains("guard.rs"), "{seen}");
    assert!(!seen.contains("SECRET-BODY"), "{seen}");
    assert!(seen.contains("`-exec cat` was not run"), "{seen}");
}

/// A capability that asks about every `read`, so the call is deferred.
struct AsksAboutReads;

impl Capability for AsksAboutReads {
    fn name(&self) -> &'static str {
        "asks-about-reads"
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            gates: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl ToolGates for AsksAboutReads {
    async fn before_tool_interactive(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        if name == "read" && ctx.call.decision.is_none() {
            ToolGate::Defer(Vec::new())
        } else {
            ToolGate::Proceed
        }
    }
}

/// The caller is shown a rerouted call as the `read` it is, and edits it as
/// one (`path`). The edit runs as the tool it is written for: a `read` edit as
/// a `read`, and an edit that turns the call into another command as `bash`,
/// never the `read` tool with a `command` it has no use for.
#[tokio::test]
async fn an_edited_approval_runs_as_the_tool_its_arguments_are_for() {
    for (edit, tool, marker) in [
        (
            serde_json::json!({ "path": "other.md" }),
            "read",
            "other-marker",
        ),
        (
            serde_json::json!({ "command": "printf edited-marker" }),
            "bash",
            "edited-marker",
        ),
    ] {
        let (dir, ctx) = workspace(&[
            ("notes.md", "alpha-marker\n"),
            ("other.md", "other-marker\n"),
        ]);
        set_session_mode(&ctx, Mode::Bypass);
        let model = ScriptedModel::new(vec![
            call_turn("b1", "bash", &bash_args("cat notes.md")),
            text_turn("done"),
        ]);
        let runner = runner_with(model, &dir, vec![Arc::new(AsksAboutReads)]);

        let first = runner
            .run_request(ctx.clone(), RunRequest::prompt("look"))
            .await
            .expect("the run ends");
        let RunEnd::Deferred(calls) = &first.end else {
            panic!("the read asks: {:?}", first.end);
        };
        assert_eq!(calls[0].tool_name, "read", "shown as the read it is");
        assert_eq!(calls[0].args, serde_json::json!({ "path": "notes.md" }));

        let (tx, mut rx) = mpsc::channel(64);
        let (second, events) = reading_events(
            runner.run_request(
                ctx,
                RunRequest::resume(vec![CallDecision {
                    call_id: "b1".into(),
                    decision: ResumeDecision::ApproveWith { args: edit.clone() },
                }])
                .history(&first.messages)
                .events(tx),
            ),
            &mut rx,
        )
        .await;
        let second = second.expect("the resume ends");
        let mut starts = Vec::new();
        for event in events {
            if let RunEvent::ToolStart { name, .. } = event {
                starts.push(name);
            }
        }
        assert_eq!(starts, [tool], "{edit}");
        let results = tool_results(&second.new_messages);
        assert!(!results.is_empty(), "{edit}: {:?}", second.end);
        assert!(results[0].contains(marker), "{edit}: {}", results[0]);
        assert!(!results[0].contains("error"), "{edit}: {}", results[0]);
    }
}

/// A folder link in the workspace to a credential folder is no way round the
/// sandbox's hidden paths: the real path is judged, not the one as spelled.
#[cfg(unix)]
#[tokio::test]
async fn a_folder_link_to_a_hidden_folder_stays_in_bash() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    std::fs::create_dir(dir.path().join(".ssh")).expect("a credential folder");
    std::fs::write(dir.path().join(".ssh/id_rsa"), "key-marker\n").expect("a key");
    std::os::unix::fs::symlink(".ssh", dir.path().join("k")).expect("a folder link");
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &bash_args("cat k/id_rsa")),
        call_turn("b2", "bash", &bash_args("cat notes.md")),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();

    let (starts, _) = run_and_see(runner(model, &dir), ctx, &requests).await;

    let tools: Vec<&str> = starts.iter().map(|(tool, _)| tool.as_str()).collect();
    assert_eq!(tools, ["bash", "read"], "{starts:?}");
}

/// A resumed run has made no request, and the one the call was deferred under
/// may have left `read` out: an approved call runs as the model wrote it, a
/// `bash` line, and is not served by a tool nobody knows was offered.
#[tokio::test]
async fn an_approved_call_on_resume_is_not_rerouted() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &bash_args("cat notes.md")),
        text_turn("done"),
    ]);
    let runner = runner_with(model, &dir, vec![Arc::new(AsksAboutReads)]);
    let first = runner
        .run_request(ctx.clone(), RunRequest::prompt("look"))
        .await
        .expect("the run ends");
    let RunEnd::Deferred(calls) = &first.end else {
        panic!("the read asks: {:?}", first.end);
    };
    assert_eq!(calls[0].tool_name, "read", "the first pass reroutes it");

    let (tx, mut rx) = mpsc::channel(64);
    let (second, events) = reading_events(
        runner.run_request(
            ctx,
            RunRequest::resume(vec![CallDecision {
                call_id: "b1".into(),
                decision: ResumeDecision::Approve,
            }])
            .history(&first.messages)
            .events(tx),
        ),
        &mut rx,
    )
    .await;
    let second = second.expect("the resume ends");

    let mut starts = Vec::new();
    for event in events {
        if let RunEvent::ToolStart { name, .. } = event {
            starts.push(name);
        }
    }
    assert_eq!(starts, ["bash"]);
    let results = tool_results(&second.new_messages);
    assert!(results[0].contains("alpha-marker"), "{}", results[0]);
    assert!(!results[0].contains("served by"), "{}", results[0]);
}
