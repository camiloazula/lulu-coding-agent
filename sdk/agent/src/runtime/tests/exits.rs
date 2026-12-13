//! How each exit of a run ends: its last events, its journal line, its result, its job.
//!
//! Every test plays one exit through `run_stream` in a one-shot session whose
//! job an earlier run started and left running, so each pins the same four
//! things: the job is stopped with a notice however the run ends, and a run
//! that failed returns its error from the handle, wherever it failed. A run
//! that tells its error in an `Error` event and returns one tells the very
//! error it returns: `Session::play` checks the two are alike by `{:?}`,
//! variant and fields, where the tests compare their text.
//!
//! Four exits are not pinned here. An invalid resume returns before the run
//! opens (`plan_resume(..)?`); `deferred_approvals.rs` pins its result. A
//! final text that cannot be decoded as the output type fails only for an
//! output that is not `String`, and every text run here is a `String` one. A
//! text reply cut at the length limit twice ends through the same
//! `Incomplete` arm as the stalled reply. And a stream that overflows after an
//! in-turn compaction pass ran is the stream error's exit with its error
//! mapped to `AgentError::Budget` (`overflow_after_pass`).

use super::*;
use capabilities_core::jobs::JobBoard;
use capabilities_core::{Hooks, RequestHooks, ToolGates, TurnAbort, TurnHooks};
use capability_io::LocalIo;

/// The name of this file's capability, which the errors it causes carry.
const CAPABILITY: &str = "exits";

/// The tool the capability defers: a call to it ends the run deferred.
const DEFERRED_TOOL: &str = "defer_me";

/// What the test's capability does to the run, besides allowing every call
/// but [`DEFERRED_TOOL`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum Meddle {
    Nothing,
    /// `before_turn` fails.
    FailStart,
    /// `before_request` removes every message.
    ClearRequest,
    /// `before_request` adds more than the window holds.
    InflateRequest,
}

struct ExitCap {
    meddle: Meddle,
}

#[async_trait::async_trait]
impl Capability for ExitCap {
    fn name(&self) -> &str {
        CAPABILITY
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            turn: Some(self),
            request: Some(self),
            gates: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl ToolGates for ExitCap {
    async fn before_tool(
        &self,
        _ctx: &CapabilityContext,
        name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        if name == DEFERRED_TOOL {
            return ToolGate::Defer(Vec::new());
        }
        ToolGate::Allow
    }
}

#[async_trait::async_trait]
impl RequestHooks for ExitCap {
    async fn before_request(&self, _ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        match self.meddle {
            Meddle::ClearRequest => edit.messages.clear(),
            Meddle::InflateRequest => edit.append_tail_context(&"lorem ipsum ".repeat(8_000)),
            Meddle::Nothing | Meddle::FailStart => {}
        }
    }
}

#[async_trait::async_trait]
impl TurnHooks for ExitCap {
    async fn before_turn(&self, _ctx: &CapabilityContext) -> Result<(), TurnAbort> {
        if self.meddle == Meddle::FailStart {
            return Err("no".to_string().into());
        }
        Ok(())
    }
}

/// A tool that answers `ok`.
fn plain_tool(name: &str) -> Tool<CapabilityContext> {
    Tool::from_def(
        ToolDef::new(
            name,
            "does nothing",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        |_ctx: CapabilityContext, _args: serde_json::Value| async {
            Ok::<String, String>("ok".to_string())
        },
    )
}

/// The structured output of a structured run.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema, PartialEq)]
struct Answer {
    answer: String,
}

/// A session with a workspace, a journal and a job an earlier run started
/// and left running; one-shot from now on.
struct Session {
    dir: tempfile::TempDir,
    _home: tempfile::TempDir,
    memory: Arc<dyn capabilities_core::SessionMemory>,
    ctx: CapabilityContext,
}

impl Session {
    async fn with_a_job() -> Self {
        let dir = tempfile::tempdir().expect("a workspace");
        let home = tempfile::tempdir().expect("a memory home");
        let memory: Arc<dyn capabilities_core::SessionMemory> =
            Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf()));
        let mut ctx = CapabilityContext::detached();
        ctx.session.id = Arc::from("20261212-exits");
        ctx.session.workspace_dirs = Arc::from([dir.path().to_path_buf()]);
        ctx.session.memory = Some(memory.clone());
        let session = Self {
            dir,
            _home: home,
            memory,
            ctx,
        };
        let job = serde_json::json!({ "command": "sleep 300", "background": true }).to_string();
        let first = ScriptedModel::new(vec![
            call_turn("b1", "bash", &job),
            text_turn("Started it."),
            text_turn("Started it, and done."),
        ]);
        let runner = Arc::new(
            session
                .runner::<String>(first, Meddle::Nothing)
                .build()
                .expect("a model"),
        );
        let (mut rx, handle) = runner.run_stream(session.ctx.clone(), "start it", vec![]);
        while rx.recv().await.is_some() {}
        handle.await.expect("joins").expect("the first run ends");
        let board = JobBoard::existing(&session.ctx.session.state).expect("a board");
        assert!(board.running().is_some(), "the job runs");
        board.set_one_shot();
        session
    }

    /// A runner over the session's workspace: io's tools, [`plain_tool`]s
    /// `noop` and [`DEFERRED_TOOL`], and an [`ExitCap`] that does `meddle`.
    fn runner<O: TypedOutput>(
        &self,
        model: ScriptedModel,
        meddle: Meddle,
    ) -> RunnerBuilder<CapabilityContext, O> {
        let io = LocalIo::with_workspace(vec![self.dir.path().to_path_buf()])
            .expect("a workspace root")
            .without_sandbox();
        let mut builder = Runner::<CapabilityContext, O>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys");
        for tool in io.tools() {
            builder = builder.tool(tool);
        }
        builder
            .tool(plain_tool("noop"))
            .tool(plain_tool(DEFERRED_TOOL))
            .capabilities(vec![Arc::new(io), Arc::new(ExitCap { meddle })])
    }

    /// The journal's lines that end a turn, in order.
    fn endings(&self) -> Vec<(history::HistoryKind, String)> {
        let layout = self.memory.layout("20261212-exits").expect("a layout");
        history::read_events_nofollow(self.dir.path(), &layout)
            .expect("a journal")
            .into_iter()
            .filter(|event| {
                matches!(
                    event.kind,
                    history::HistoryKind::TurnCompleted
                        | history::HistoryKind::TurnErrored
                        | history::HistoryKind::TurnIncomplete
                        | history::HistoryKind::TurnDeferred
                )
            })
            .map(|event| (event.kind, event.summary.unwrap_or_default()))
            .collect()
    }

    /// Play the run `runner` builds to its end.
    async fn play<O: TypedOutput + std::fmt::Debug>(
        &self,
        runner: RunnerBuilder<CapabilityContext, O>,
    ) -> Exit {
        let earlier = self.endings().len();
        let runner = Arc::new(runner.build().expect("a model"));
        let (mut rx, handle) = runner.run_stream(self.ctx.clone(), "go", vec![]);
        let mut tail = Vec::new();
        let mut told = None;
        while let Some(event) = rx.recv().await {
            if let RunEvent::Error(error) = &event {
                told = Some(format!("{error:?}"));
            }
            // A failed stream sends no terminal event: its tail starts at
            // the job's notice.
            let terminal = matches!(
                event,
                RunEvent::FinalOutput(_)
                    | RunEvent::TurnIncomplete(_)
                    | RunEvent::Deferred(_)
                    | RunEvent::Error(_)
                    | RunEvent::Nudged {
                        kind: crate::NudgeKind::JobStopped,
                        ..
                    }
            );
            if terminal || !tail.is_empty() {
                tail.push(word(&event));
            }
        }
        let result = handle.await.expect("joins");
        if let (Some(told), Err(error)) = (&told, &result) {
            assert_eq!(
                *told,
                format!("{error:?}"),
                "the Error event carries the error the run returns"
            );
        }
        let returned = result.map(|_| ()).map_err(|error| error.to_string());
        let board = JobBoard::existing(&self.ctx.session.state).expect("a board");
        let job = if board.running().is_some() {
            Job::LeftRunning
        } else {
            Job::Stopped
        };
        board.kill_now();
        Exit {
            tail,
            journal: self.endings().split_off(earlier),
            returned,
            job,
        }
    }
}

/// What became of the job a one-shot run ended with.
#[derive(Debug, PartialEq, Eq)]
enum Job {
    Stopped,
    LeftRunning,
}

/// How a run ended.
#[derive(Debug, PartialEq)]
struct Exit {
    /// Its events from the first terminal one (`FinalOutput`,
    /// `TurnIncomplete`, `Deferred`, `Error`, or the job's
    /// `Nudged JobStopped` when there is none) on, each by [`word`].
    tail: Vec<String>,
    /// What it journaled to end its turn.
    journal: Vec<(history::HistoryKind, String)>,
    /// What its handle returned: the error's text for an `Err`.
    returned: Result<(), String>,
    job: Job,
}

/// An event as a test reads it: the variant's name, with what tells one
/// ending from another.
fn word<O: std::fmt::Debug>(event: &RunEvent<O>) -> String {
    match event {
        RunEvent::FinalOutput(output) => format!("FinalOutput {output:?}"),
        RunEvent::TurnIncomplete(ending) => format!("TurnIncomplete {}", ending.summary()),
        RunEvent::Deferred(calls) => {
            let names: Vec<&str> = calls.iter().map(|call| call.tool_name.as_str()).collect();
            format!("Deferred {}", names.join(", "))
        }
        RunEvent::Error(error) => format!("Error {error}"),
        RunEvent::Nudged { kind, .. } => format!("Nudged {kind:?}"),
        other => {
            let debug = format!("{other:?}");
            debug
                .split([' ', '(', '{'])
                .next()
                .unwrap_or_default()
                .to_string()
        }
    }
}

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(ToString::to_string).collect()
}

/// An ending journaled as `kind`, with `summary`.
fn line(kind: history::HistoryKind, summary: &str) -> Vec<(history::HistoryKind, String)> {
    vec![(kind, summary.to_string())]
}

/// A run that ends incomplete: `TurnIncomplete` and `Done`, the job stopped
/// with a notice, the journal's line the ending's summary, and `Ok`.
fn incomplete(exit: &Exit, summary: &str) {
    assert_eq!(
        *exit,
        Exit {
            tail: words(&[
                &format!("TurnIncomplete {summary}"),
                "Done",
                "Nudged JobStopped"
            ]),
            journal: line(history::HistoryKind::TurnIncomplete, summary),
            returned: Ok(()),
            job: Job::Stopped,
        }
    );
}

#[tokio::test]
async fn a_text_answer_ends_completed_and_stops_the_job() {
    let session = Session::with_a_job().await;
    let model = ScriptedModel::new(vec![text_turn("Done.")]);
    let exit = session
        .play(session.runner::<String>(model, Meddle::Nothing))
        .await;
    assert_eq!(
        exit,
        Exit {
            tail: words(&["FinalOutput \"Done.\"", "Done", "Nudged JobStopped"]),
            journal: line(history::HistoryKind::TurnCompleted, "turn completed"),
            returned: Ok(()),
            job: Job::Stopped,
        }
    );
}

#[tokio::test]
async fn an_accepted_finish_call_ends_completed_and_stops_the_job() {
    let session = Session::with_a_job().await;
    let model = ScriptedModel::new(vec![call_turn("f1", "_return_output", r#"{"answer":"x"}"#)]);
    let exit = session
        .play(session.runner::<Answer>(model, Meddle::Nothing))
        .await;
    assert_eq!(
        exit,
        Exit {
            tail: words(&[
                "FinalOutput Answer { answer: \"x\" }",
                "Done",
                "Nudged JobStopped"
            ]),
            journal: line(
                history::HistoryKind::TurnCompleted,
                "structured output accepted"
            ),
            returned: Ok(()),
            job: Job::Stopped,
        }
    );
}

#[tokio::test]
async fn a_rejected_finish_call_fails_and_stops_the_job() {
    let session = Session::with_a_job().await;
    let model = ScriptedModel::new(vec![call_turn("f1", "_return_output", "{}")]);
    let exit = session
        .play(
            session
                .runner::<Answer>(model, Meddle::Nothing)
                .max_repair_attempts(0),
        )
        .await;
    let error = "output parse: missing field `answer`";
    assert_eq!(
        exit,
        Exit {
            tail: words(&[&format!("Error {error}"), "Nudged JobStopped"]),
            journal: line(history::HistoryKind::TurnErrored, error),
            returned: Err(error.to_string()),
            job: Job::Stopped,
        }
    );
}

#[tokio::test]
async fn a_text_reply_to_a_structured_run_fails() {
    let session = Session::with_a_job().await;
    let model = ScriptedModel::new(vec![text_turn("plain words")]);
    let exit = session
        .play(
            session
                .runner::<Answer>(model, Meddle::Nothing)
                .max_repair_attempts(0),
        )
        .await;
    let error = "model did not call _return_output";
    assert_eq!(
        exit,
        Exit {
            tail: words(&[&format!("Error {error}"), "Nudged JobStopped"]),
            journal: line(history::HistoryKind::TurnErrored, error),
            returned: Err(error.to_string()),
            job: Job::Stopped,
        }
    );
}

/// No `Error` event is sent: the handle returns the error.
#[tokio::test]
async fn a_stream_error_fails_and_stops_the_job() {
    let session = Session::with_a_job().await;
    let model = ScriptedModel::new(vec![text_turn("never read")]).failing(&[0]);
    let exit = session
        .play(session.runner::<String>(model, Meddle::Nothing))
        .await;
    let error = "model: stream error: the model server went away";
    assert_eq!(
        exit,
        Exit {
            tail: words(&["Nudged JobStopped"]),
            journal: line(history::HistoryKind::TurnErrored, error),
            returned: Err(error.to_string()),
            job: Job::Stopped,
        }
    );
}

/// A request refused before it is assembled journals nothing.
#[tokio::test]
async fn a_request_refused_before_assembly_fails() {
    let session = Session::with_a_job().await;
    let model = ScriptedModel::new(vec![text_turn("never read")]).with_context_window(4_096);
    let exit = session
        .play(
            session
                .runner::<String>(model, Meddle::Nothing)
                .system_prompt("lorem ipsum ".repeat(4_000)),
        )
        .await;
    assert_eq!(exit.tail.len(), 2, "{:?}", exit.tail);
    assert!(exit.tail[0].starts_with("Error context full: "), "{exit:?}");
    assert_eq!(exit.tail[1], "Nudged JobStopped");
    assert_eq!(exit.journal, []);
    assert_eq!(
        exit.returned,
        Err(exit.tail[0]["Error ".len()..].to_string())
    );
    assert_eq!(exit.job, Job::Stopped);
}

#[tokio::test]
async fn a_request_refused_after_assembly_fails() {
    let session = Session::with_a_job().await;
    let model = ScriptedModel::new(vec![text_turn("never read")]).with_context_window(8_192);
    let exit = session
        .play(session.runner::<String>(model, Meddle::InflateRequest))
        .await;
    assert_eq!(exit.tail.len(), 2, "{:?}", exit.tail);
    assert!(exit.tail[0].starts_with("Error context full: "), "{exit:?}");
    assert_eq!(exit.tail[1], "Nudged JobStopped");
    assert_eq!(
        exit.journal,
        line(
            history::HistoryKind::TurnErrored,
            "context full after request assembly"
        )
    );
    assert_eq!(
        exit.returned,
        Err(exit.tail[0]["Error ".len()..].to_string())
    );
    assert_eq!(exit.job, Job::Stopped);
}

#[tokio::test]
async fn an_invalid_request_fails() {
    let session = Session::with_a_job().await;
    let model = ScriptedModel::new(vec![text_turn("never read")]);
    let exit = session
        .play(session.runner::<String>(model, Meddle::ClearRequest))
        .await;
    let error = "before_request hooks produced an invalid request: \
                 before_request hooks removed every request message";
    assert_eq!(
        exit,
        Exit {
            tail: words(&[&format!("Error {error}"), "Nudged JobStopped"]),
            journal: line(history::HistoryKind::TurnErrored, error),
            returned: Err(error.to_string()),
            job: Job::Stopped,
        }
    );
}

#[tokio::test]
async fn a_failed_start_fails() {
    let session = Session::with_a_job().await;
    let model = ScriptedModel::new(vec![text_turn("never read")]);
    let exit = session
        .play(session.runner::<String>(model, Meddle::FailStart))
        .await;
    let error = format!("capability '{CAPABILITY}' could not start the turn: no");
    assert_eq!(
        exit,
        Exit {
            tail: words(&[&format!("Error {error}"), "Nudged JobStopped"]),
            journal: line(
                history::HistoryKind::TurnErrored,
                &format!("capability '{CAPABILITY}' could not start: no")
            ),
            returned: Err(error),
            job: Job::Stopped,
        }
    );
}

#[tokio::test]
async fn a_stalled_reply_ends_incomplete() {
    let session = Session::with_a_job().await;
    let stall = "Let me read the file:";
    let model = ScriptedModel::new(vec![text_turn(stall), text_turn(stall)]);
    let exit = session
        .play(session.runner::<String>(model, Meddle::Nothing))
        .await;
    incomplete(&exit, &format!("stalled: {stall}"));
}

#[tokio::test]
async fn a_stream_broken_twice_ends_incomplete() {
    let session = Session::with_a_job().await;
    let half = || {
        vec![
            StreamEvent::ToolCallStart {
                id: "n1".into(),
                name: "noop".into(),
            },
            StreamEvent::ToolCallArgsDelta {
                id: "n1".into(),
                fragment: r#"{"a"#.into(),
            },
        ]
    };
    let model = ScriptedModel::new(vec![half(), half()]).truncating(&[0, 1]);
    let exit = session
        .play(session.runner::<String>(model, Meddle::Nothing))
        .await;
    incomplete(&exit, "truncated: noop");
}

#[tokio::test]
async fn a_reply_cut_twice_ends_incomplete() {
    let session = Session::with_a_job().await;
    let cut = |n: u32| {
        let mut turn = call_turn(&format!("w{n}"), "noop", "{}");
        turn.pop();
        turn.extend([
            StreamEvent::ToolCallStart {
                id: format!("h{n}"),
                name: "noop".into(),
            },
            StreamEvent::ToolCallArgsDelta {
                id: format!("h{n}"),
                fragment: r#"{"a"#.into(),
            },
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::MaxTokens),
            },
        ]);
        turn
    };
    let model = ScriptedModel::new(vec![cut(1), cut(2)]);
    let exit = session
        .play(session.runner::<String>(model, Meddle::Nothing))
        .await;
    incomplete(&exit, "max_tokens: noop");
}

/// A reply cut twice with no call whole in it ends where it is cut, before
/// any batch runs.
#[tokio::test]
async fn a_reply_cut_twice_with_nothing_whole_ends_incomplete() {
    let session = Session::with_a_job().await;
    let half = |n: u32| {
        vec![
            StreamEvent::ToolCallStart {
                id: format!("h{n}"),
                name: "noop".into(),
            },
            StreamEvent::ToolCallArgsDelta {
                id: format!("h{n}"),
                fragment: r#"{"a"#.into(),
            },
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::MaxTokens),
            },
        ]
    };
    let model = ScriptedModel::new(vec![half(1), half(2)]);
    let exit = session
        .play(session.runner::<String>(model, Meddle::Nothing))
        .await;
    incomplete(&exit, "max_tokens: noop");
}

#[tokio::test]
async fn thinking_stopped_twice_ends_incomplete() {
    let session = Session::with_a_job().await;
    let block = "I should look at the file again before I answer anything at all.\n";
    let repeats = || -> Vec<StreamEvent> {
        (0..4)
            .map(|_| StreamEvent::ThinkingDelta(block.repeat(8)))
            .chain(text_turn("never read"))
            .collect()
    };
    let model = ScriptedModel::new(vec![repeats(), repeats()]);
    let exit = session
        .play(session.runner::<String>(model, Meddle::Nothing))
        .await;
    incomplete(&exit, "thinking_stopped");
}

#[tokio::test]
async fn a_report_at_the_step_limit_ends_incomplete() {
    let session = Session::with_a_job().await;
    let model = ScriptedModel::new(vec![
        call_turn("n1", "noop", "{}"),
        text_turn("I ran noop."),
    ]);
    let exit = session
        .play(
            session
                .runner::<String>(model, Meddle::Nothing)
                .max_iterations(1),
        )
        .await;
    incomplete(&exit, "iteration_cap: 1");
}

#[tokio::test]
async fn no_report_at_the_step_limit_ends_incomplete_on_the_summary() {
    let session = Session::with_a_job().await;
    let model = ScriptedModel::new(vec![
        call_turn("n1", "noop", "{}"),
        call_turn("n2", "noop", "{}"),
        call_turn("n3", "noop", "{}"),
    ]);
    let exit = session
        .play(
            session
                .runner::<String>(model, Meddle::Nothing)
                .max_iterations(1),
        )
        .await;
    // The summary streams as text before the ending.
    incomplete(&exit, "iteration_cap: 1");
}

#[tokio::test]
async fn a_deferred_call_ends_deferred() {
    let session = Session::with_a_job().await;
    let model = ScriptedModel::new(vec![call_turn("d1", DEFERRED_TOOL, "{}")]);
    let exit = session
        .play(session.runner::<String>(model, Meddle::Nothing))
        .await;
    assert_eq!(
        exit,
        Exit {
            tail: words(&[
                &format!("Deferred {DEFERRED_TOOL}"),
                "Done",
                "Nudged JobStopped"
            ]),
            journal: line(
                history::HistoryKind::TurnDeferred,
                &format!("1 tool call(s) await a decision: {DEFERRED_TOOL}")
            ),
            returned: Ok(()),
            job: Job::Stopped,
        }
    );
}
