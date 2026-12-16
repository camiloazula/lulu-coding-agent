//! What a call that did not run leaves behind it, against a call that ran:
//! the body the model is answered with, the run's report, the result-equality
//! guard, the poll guard and the served-by-`read` note. Each test plays a
//! scripted model through the real run loop and the real io tools, with a
//! gate that refuses the calls the test names.

use super::*;
use capabilities_core::jobs::JobBoard;
use capabilities_core::ToolGates;
use capability_io::LocalIo;

/// A gate that refuses the calls `refuses` picks, with `reason`, and allows
/// every other call, so a writable tool runs.
struct Refuses {
    refuses: fn(&str, &serde_json::Value) -> bool,
    reason: String,
}

impl Capability for Refuses {
    fn name(&self) -> &'static str {
        "refuses"
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            gates: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl ToolGates for Refuses {
    async fn before_tool(
        &self,
        _ctx: &CapabilityContext,
        name: &str,
        _read_only: bool,
        args: &mut serde_json::Value,
    ) -> ToolGate {
        if (self.refuses)(name, args) {
            ToolGate::deny(self.reason.clone())
        } else {
            ToolGate::Proceed
        }
    }

    async fn before_tool_interactive(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        ToolGate::Allow
    }
}

/// A temporary workspace holding `files`, and a context rooted in it.
fn workspace(files: &[(&str, &str)]) -> (tempfile::TempDir, CapabilityContext) {
    let dir = tempfile::tempdir().expect("temp workspace");
    for (name, body) in files {
        std::fs::write(dir.path().join(name), body).expect("write fixture");
    }
    let mut ctx = CapabilityContext::detached();
    ctx.session.id = Arc::from("settled-calls");
    ctx.session.workspace_dirs = Arc::from([dir.path().to_path_buf()]);
    (dir, ctx)
}

/// A runner with the real io tools over `dir`, `gate` its only other
/// capability, and at most `steps` steps.
fn runner(
    model: ScriptedModel,
    dir: &tempfile::TempDir,
    gate: Refuses,
    steps: u32,
) -> Arc<Runner<CapabilityContext, String>> {
    let io = LocalIo::with_workspace(vec![dir.path().to_path_buf()])
        .expect("a workspace root")
        .without_sandbox();
    let mut builder = Runner::<CapabilityContext, String>::builder()
        .model_arc(Arc::new(model))
        .system_prompt("sys")
        .max_iterations(steps);
    for tool in io.tools() {
        builder = builder.tool(tool);
    }
    Arc::new(
        builder
            .capabilities(vec![Arc::new(io), Arc::new(gate)])
            .build()
            .expect("test agent has a model"),
    )
}

/// One reply that makes every call in `calls`, as `(id, tool, arguments)`.
fn calls_turn(calls: &[(&str, &str, &str)]) -> Vec<StreamEvent> {
    let mut turn = Vec::new();
    for (id, name, args) in calls {
        turn.push(StreamEvent::ToolCallStart {
            id: (*id).into(),
            name: (*name).into(),
        });
        turn.push(StreamEvent::ToolCallArgsDelta {
            id: (*id).into(),
            fragment: (*args).into(),
        });
        turn.push(StreamEvent::ToolCallEnd { id: (*id).into() });
    }
    turn.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::ToolUse),
    });
    turn
}

fn write_args(path: &str) -> String {
    serde_json::json!({ "path": path, "content": "new\n" }).to_string()
}

fn bash_args(command: &str) -> String {
    serde_json::json!({ "command": command }).to_string()
}

/// What each call ended with, by call id, and how it was held, as the run
/// told a frontend.
async fn play(
    runner: Arc<Runner<CapabilityContext, String>>,
    ctx: CapabilityContext,
) -> Vec<(String, String, Option<crate::Held>)> {
    let (mut rx, handle) = runner.run_stream(ctx, "go", vec![]);
    let mut ends = Vec::new();
    while let Some(event) = rx.recv().await {
        if let RunEvent::ToolEnd {
            call_id,
            result,
            held,
        } = event
        {
            ends.push((call_id, result, held));
        }
    }
    handle.await.expect("joins").expect("the run ends");
    ends
}

/// A refused call is answered with the refusal's own body, and the report
/// the run writes for a model that gives none lists only the call that ran.
#[tokio::test]
async fn a_refused_call_is_answered_with_its_refusal_and_left_out_of_the_report() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha\n")]);
    let gate = Refuses {
        refuses: |name, _| name == "write",
        reason: "writes wait for review".into(),
    };
    // The report is cut at the length limit with nothing whole: the run
    // writes it.
    let cut_report = vec![
        StreamEvent::TextDelta("Found so far: ".into()),
        StreamEvent::ToolCallStart {
            id: "c3".into(),
            name: "read".into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: "c3".into(),
            fragment: r#"{"path": ""#.into(),
        },
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::MaxTokens),
        },
    ];
    let read = serde_json::json!({ "path": "notes.md" }).to_string();
    let model = ScriptedModel::new(vec![
        calls_turn(&[
            ("c1", "read", &read),
            ("c2", "write", &write_args("out.txt")),
        ]),
        cut_report,
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir, gate, 1)
        .run_request(ctx, RunRequest::prompt("go"))
        .await
        .expect("the run ends");

    let sent = results_as_sent(&requests.lock().expect("requests"));
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(
        sent[1].contains("denied: writes wait for review"),
        "{}",
        sent[1]
    );
    assert!(!dir.path().join("out.txt").exists());
    let report = result
        .new_messages
        .last()
        .expect("a last message")
        .text_content();
    assert!(report.contains("gave no report"), "{report}");
    let lines: Vec<&str> = report
        .lines()
        .filter(|line| line.starts_with("- "))
        .collect();
    assert_eq!(lines.len(), 1, "{report}");
    assert!(lines[0].starts_with("- read"), "{report}");
}

/// Today's behaviour, pinned as it is: two different calls refused with the
/// same body of `REDUNDANT_RESULT_MIN_BYTES` or more. The refused call is
/// counted by the result-equality guard, so the second is answered with the
/// guard's "redundant result", not with its refusal.
#[tokio::test]
async fn today_a_second_long_refusal_alike_is_answered_as_a_redundant_result() {
    let (dir, ctx) = workspace(&[]);
    let reason = "writes wait for review. ".repeat(30);
    assert!(reason.len() >= REDUNDANT_RESULT_MIN_BYTES);
    let gate = Refuses {
        refuses: |name, _| name == "write",
        reason: reason.clone(),
    };
    let model = ScriptedModel::new(vec![
        call_turn("w1", "write", &write_args("a.txt")),
        call_turn("w2", "write", &write_args("b.txt")),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();

    play(runner(model, &dir, gate, 20), ctx).await;

    let sent = results_as_sent(&requests.lock().expect("requests"));
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(
        sent[0].contains("denied: writes wait for review"),
        "{}",
        sent[0]
    );
    assert!(
        sent[1].contains(
            "redundant result: this `write` result is identical to your earlier `write` result"
        ),
        "{}",
        sent[1]
    );
    assert!(!sent[1].contains("denied:"), "{}", sent[1]);
}

/// Today's behaviour, pinned as it is: a refused `wait` starts the poll
/// guard's count over, as a `wait` that ran does. Two polls of the job's
/// log, the refused `wait`, and the third and fourth polls still run; the
/// fifth, the third since the `wait`, is held.
#[tokio::test]
async fn today_a_refused_wait_starts_the_poll_count_over() {
    let (dir, ctx) = workspace(&[("build.log", "compiling\n")]);
    let gate = Refuses {
        refuses: |name, _| name == "wait",
        reason: "waiting is not allowed here".into(),
    };
    let background = serde_json::json!({ "command": "sleep 300", "background": true });
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &background.to_string()),
        call_turn("p1", "bash", &bash_args("sleep 0; tail -n 5 build.log")),
        call_turn("p2", "bash", &bash_args("sleep 0.1; tail -n 10 build.log")),
        call_turn("w1", "wait", "{}"),
        call_turn("p3", "bash", &bash_args("sleep 0.2; tail -n 20 build.log")),
        call_turn("p4", "bash", &bash_args("sleep 0.3; tail -n 30 build.log")),
        call_turn("p5", "bash", &bash_args("sleep 0.4; tail -n 40 build.log")),
        text_turn("done"),
    ]);

    let ends = play(runner(model, &dir, gate, 20), ctx.clone()).await;

    if let Some(board) = JobBoard::existing(&ctx.session.state) {
        board.kill_now();
    }
    let end = |id: &str| {
        ends.iter()
            .find(|(call_id, _, _)| call_id == id)
            .unwrap_or_else(|| panic!("no end for {id}: {ends:?}"))
    };
    assert!(
        end("w1").1.contains("denied: waiting is not allowed here"),
        "{ends:?}"
    );
    for poll in ["p1", "p2", "p3", "p4"] {
        assert_eq!(end(poll).2, None, "{poll}: {ends:?}");
    }
    assert_eq!(end("p5").2, Some(crate::Held::PollingJob), "{ends:?}");
}

/// A `bash` line that only reads a file is served by `read`: when it runs it
/// says so, and when the gate refuses the read it is answered with the
/// refusal alone.
#[tokio::test]
async fn a_refused_line_served_by_read_carries_no_note() {
    let (dir, ctx) = workspace(&[("open.md", "open-marker\n"), ("held.md", "held-marker\n")]);
    let gate = Refuses {
        refuses: |name, args| name == "read" && args["path"] == "held.md",
        reason: "this file is not to be read".into(),
    };
    let model = ScriptedModel::new(vec![
        call_turn("r1", "bash", &bash_args("cat open.md")),
        call_turn("r2", "bash", &bash_args("cat held.md")),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();

    play(runner(model, &dir, gate, 20), ctx).await;

    let sent = results_as_sent(&requests.lock().expect("requests"));
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent[0].contains("open-marker"), "{}", sent[0]);
    assert!(sent[0].contains("served by `read`"), "{}", sent[0]);
    assert!(
        sent[1].contains("denied: this file is not to be read"),
        "{}",
        sent[1]
    );
    assert!(!sent[1].contains("held-marker"), "{}", sent[1]);
    assert!(!sent[1].contains("served by"), "{}", sent[1]);
}
