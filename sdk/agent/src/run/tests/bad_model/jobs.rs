//! A command that outlives its foreground budget, or that the model starts in
//! the background, is the session's one job, and a weak model has habits
//! around it: it polls the job's log with a new `sleep` each time (86 polls
//! in one measured run), answers while the job still runs, forgets the job
//! ended, and pipes a slow command through `tail`, whose output a kill would
//! lose. Each test plays one habit through the real run loop and the real io
//! tools with small real timings.
//!
//! A job here waits for a file the test's model creates ([`let_go`]), so what
//! ends it is a step of the script and no clock decides a test: the step
//! returns once the job's shell is gone, and [`JobSeenOver`] holds the run until
//! lulu has seen it too, so what comes after it finds the job over, however slow
//! the machine.
use super::*;
use crate::{Held, NudgeKind};
use capabilities_core::jobs::JobBoard;
use capabilities_core::{Hooks, ToolResultHooks};

mod earlier_runs;
mod test_runs;
mod waits;

/// A job that runs until the file `go` exists, writing `line` as it ends. Its
/// shell's pid is in `job.pid` first, for [`let_go`].
pub(super) fn until_go(line: &str) -> String {
    format!("echo $$ > job.pid; while [ ! -f go ]; do sleep 0.1; done; echo {line}")
}

/// The foreground command that ends a job waiting for `go`: it makes the file,
/// and returns once the process in `job.pid` has ended and been reaped. A
/// command beside a running job stays in the foreground, so this one never
/// becomes a job of its own.
pub(super) fn let_go() -> String {
    command(r#"touch go; while kill -0 "$(cat job.pid)" 2>/dev/null; do sleep 0.05; done"#)
}

/// Holds the run after [`let_go`]'s command until the job board has the job
/// over. The job's shell is gone a little before lulu has read the end of its
/// output, and the news of its end goes in the next request only once it has.
pub(super) struct JobSeenOver;

impl Capability for JobSeenOver {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "job-seen-over"
    }
    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            results: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl ToolResultHooks for JobSeenOver {
    async fn after_tool(
        &self,
        ctx: &CapabilityContext,
        _name: &str,
        args: &serde_json::Value,
        _result: &mut String,
    ) {
        if serde_json::from_str::<serde_json::Value>(&let_go()).unwrap() != *args {
            return;
        }
        let running = JobBoard::existing(&ctx.session.state).and_then(|board| board.current());
        if let Some((_, process)) = running {
            process.finished(std::time::Duration::from_secs(30)).await;
        }
    }
}

fn background(command: &str) -> String {
    serde_json::json!({ "command": command, "background": true }).to_string()
}

fn command(command: &str) -> String {
    serde_json::json!({ "command": command }).to_string()
}

/// A runner over `dir` whose foreground budget, and so its `wait`, is
/// `secs`.
fn jobs_runner(
    model: ScriptedModel,
    dir: &tempfile::TempDir,
    secs: u64,
) -> Arc<Runner<CapabilityContext, String>> {
    let io = LocalIo::with_workspace(vec![dir.path().to_path_buf()])
        .expect("a workspace root")
        .without_sandbox()
        .with_foreground_secs(secs);
    runner_over(
        model,
        io,
        vec![Arc::new(JobSeenOver)],
        None,
        Vec::new(),
        capability_grounding::register(),
    )
}

/// What a run did that these tests look at.
struct Seen {
    /// Each call's result and the guard that held it, by call id.
    ends: Vec<(String, String, Option<Held>)>,
    nudges: Vec<(NudgeKind, String)>,
    messages: Vec<Message>,
    /// The label each call started with, by call id.
    labels: Vec<(String, model::ToolLabel)>,
    /// What each call reported while it ran, by call id.
    printed: Vec<(String, String)>,
}

impl Seen {
    fn result(&self, call_id: &str) -> &str {
        self.ends
            .iter()
            .find(|(id, _, _)| id == call_id)
            .map_or_else(
                || panic!("no result for {call_id}"),
                |(_, result, _)| result.as_str(),
            )
    }

    fn held(&self, call_id: &str) -> Option<Held> {
        self.ends
            .iter()
            .find(|(id, _, _)| id == call_id)
            .and_then(|(_, _, held)| *held)
    }

    fn label(&self, call_id: &str) -> String {
        self.labels
            .iter()
            .find(|(id, _)| id == call_id)
            .map_or_else(
                || panic!("no label for {call_id}"),
                |(_, label)| label.text(),
            )
    }

    fn printed(&self, call_id: &str) -> String {
        self.printed
            .iter()
            .filter(|(id, _)| id == call_id)
            .map(|(_, text)| text.as_str())
            .collect()
    }

    fn nudged(&self, kind: NudgeKind) -> usize {
        self.nudges
            .iter()
            .filter(|(nudge_kind, _)| *nudge_kind == kind)
            .count()
    }
}

async fn play(runner: Arc<Runner<CapabilityContext, String>>, ctx: CapabilityContext) -> Seen {
    let (mut rx, handle) = runner.run_stream(ctx, "go", vec![]);
    let mut seen = Seen {
        ends: Vec::new(),
        nudges: Vec::new(),
        messages: Vec::new(),
        labels: Vec::new(),
        printed: Vec::new(),
    };
    while let Some(event) = rx.recv().await {
        match event {
            RunEvent::ToolStart { call_id, label, .. } => seen.labels.push((call_id, label)),
            RunEvent::ToolProgress { call_id, chunk, .. } => {
                seen.printed.push((call_id, chunk));
            }
            RunEvent::ToolEnd {
                call_id,
                result,
                held,
            } => seen.ends.push((call_id, result, held)),
            RunEvent::Nudged { kind, text, .. } => {
                seen.nudges.push((kind, text.unwrap_or_default()));
            }
            _ => {}
        }
    }
    seen.messages = handle.await.expect("joins").expect("the run ends");
    seen
}

/// The job the session still has, if any, ended so no process outlives the
/// test.
fn end_job(ctx: &CapabilityContext) {
    if let Some(board) = JobBoard::existing(&ctx.session.state) {
        board.kill_now();
    }
}
