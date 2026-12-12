//! A command that outlives its foreground budget, or that the model starts in
//! the background, is the session's one job, and a weak model has habits
//! around it: it polls the job's log with a new `sleep` each time (86 polls
//! in one measured run), answers while the job still runs, forgets the job
//! ended, and pipes a slow command through `tail`, whose output a kill would
//! lose. Each test plays one habit through the real run loop and the real io
//! tools with small real timings (`docs/design/weak-model-guards.md`,
//! "Polling a job").
//!
//! A job here waits for a file the test's model creates (`touch go`), so what
//! ends it is a step of the script and no clock decides a test.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::*;
use crate::{Held, NudgeKind};
use capabilities_core::jobs::JobBoard;

/// A job that runs until the file `go` exists, writing `line` as it ends.
fn until_go(line: &str) -> String {
    format!("while [ ! -f go ]; do sleep 0.1; done; echo {line}")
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
        Vec::new(),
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
        self.nudges.iter().filter(|(k, _)| *k == kind).count()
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
    if let Some(board) = JobBoard::existing(&ctx.session_state) {
        board.kill_now();
    }
}

/// The whole life of a job: started with `background`, waited on while it
/// runs (the cap returns "still running" and kills nothing), let go on, and
/// waited on again for its output and exit code.
#[tokio::test]
async fn a_background_job_is_waited_on_until_it_ends() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &background(&until_go("built-ok"))),
        call_turn("w1", "wait", "{}"),
        call_turn("g1", "bash", &command("touch go")),
        call_turn("w2", "wait", "{}"),
        text_turn("The build finished."),
    ]);

    let seen = play(jobs_runner(model, &dir, 1), ctx.clone()).await;

    assert!(seen.result("b1").contains("job 1"), "{}", seen.result("b1"));
    assert!(
        seen.result("w1").contains("still running"),
        "{}",
        seen.result("w1")
    );
    let ended = seen.result("w2");
    assert!(ended.contains("built-ok"), "{ended}");
    assert!(ended.contains("\"exit\":0"), "{ended}");
    assert!(ended.contains("job 1 ended"), "{ended}");
    // The model waited on it and answered with nothing running: no hold.
    assert_eq!(seen.nudged(NudgeKind::JobRunning), 0);
    assert_eq!(seen.nudged(NudgeKind::JobEnded), 0);
    end_job(&ctx);
}

/// A `wait` and a `stop` take no arguments, so the run names the job they are
/// about when they start (`Wait for the command`), a `wait` streams the lines
/// the job writes while it blocks, and the number of the job they are about
/// reaches the frontend and never the model.
#[tokio::test]
async fn a_wait_and_a_stop_name_their_job_and_a_wait_streams_its_lines() {
    use model::tool_display::command_label;
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    // It ends a while after the `background` call returns (its 2 s grace),
    // inside the `wait`, which blocks for up to 10 s.
    let job = "echo building; sleep 4; echo built-ok";
    let second = "sleep 30; echo never";
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &background(job)),
        call_turn("w1", "wait", "{}"),
        call_turn("b2", "bash", &background(second)),
        call_turn("s1", "stop", "{}"),
        text_turn("Done."),
    ]);

    let seen = play(jobs_runner(model, &dir, 10), ctx.clone()).await;

    assert_eq!(seen.label("b1"), format!("Run {}", command_label(job)));
    assert_eq!(seen.label("w1"), format!("Wait for {}", command_label(job)));
    assert_eq!(seen.label("s1"), format!("Stop {}", command_label(second)));
    let ended = seen.result("w1");
    assert!(ended.contains("job 1 ended"), "{ended}");
    assert!(
        ended.contains("\"of_job\":1"),
        "the frontend has it: {ended}"
    );
    assert!(seen.result("s1").contains("\"of_job\":2"));
    let results = tool_results(&seen.messages);
    assert!(
        results.iter().all(|result| !result.contains("of_job")),
        "the model never reads it: {results:?}"
    );
    // The lines the job wrote since the model last saw its output stream while
    // the call waits (`building` was in the answer to `b1`).
    assert_eq!(seen.printed("w1"), "built-ok\n");
    end_job(&ctx);
}

/// `wait` called again and again on a job that is still running is what the
/// model was told to do: it is no repeat, and no redundant result.
#[tokio::test]
async fn wait_is_never_refused_as_a_repeat() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &background("sleep 300")),
        call_turn("w1", "wait", "{}"),
        call_turn("w2", "wait", "{}"),
        call_turn("w3", "wait", "{}"),
        call_turn("w4", "wait", "{}"),
        call_turn("s1", "stop", "{}"),
        text_turn("I stopped the server."),
    ]);

    let seen = play(jobs_runner(model, &dir, 1), ctx.clone()).await;

    for call in ["w1", "w2", "w3", "w4"] {
        let result = seen.result(call);
        assert!(result.contains("still running"), "{call}: {result}");
        assert_eq!(seen.held(call), None, "{call}");
    }
    assert!(
        seen.result("s1").contains("stopped job 1"),
        "{}",
        seen.result("s1")
    );
    // Stopped, so nothing was left to hold the answer for.
    assert_eq!(seen.nudged(NudgeKind::JobRunning), 0);
    assert!(JobBoard::existing(&ctx.session_state)
        .expect("a board")
        .running()
        .is_none());
}

/// The measured habit: each poll of the job's log has its own `sleep` and
/// its own window, so no call repeats another. The first two run; the third
/// is held and says `wait`, and so is the fourth; `wait` then answers.
#[tokio::test]
async fn polling_the_jobs_log_is_held_and_sent_to_wait() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let job = format!("({}) > build.log 2>&1", until_go("compiled"));
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &background(&job)),
        call_turn("p1", "bash", &command("sleep 0; tail -n 5 build.log")),
        call_turn("p2", "bash", &command("sleep 0.1; tail -n 10 build.log")),
        call_turn("p3", "bash", &command("sleep 0.2; tail -n 20 build.log")),
        call_turn("p4", "bash", &command("cat build.log")),
        call_turn("g1", "bash", &command("touch go")),
        call_turn("w1", "wait", "{}"),
        text_turn("It compiled."),
    ]);

    let seen = play(jobs_runner(model, &dir, 2), ctx.clone()).await;

    assert_eq!(seen.held("p1"), None);
    assert_eq!(seen.held("p2"), None);
    for call in ["p3", "p4"] {
        assert_eq!(seen.held(call), Some(Held::PollingJob), "{call}");
        let result = seen.result(call);
        assert!(result.contains("Call `wait`"), "{call}: {result}");
        assert!(
            result.contains("build.log") && result.contains("job 1"),
            "{result}"
        );
    }
    // Its output went to the log: `wait` says the job ended, with its code.
    let ended = seen.result("w1");
    assert!(
        ended.contains("job 1 ended") && ended.contains("\"exit\":0"),
        "{ended}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("build.log")).expect("the log"),
        "compiled\n"
    );
    end_job(&ctx);
}

/// Reading source files while a job runs is work, not polling.
#[tokio::test]
async fn reading_other_files_while_a_job_runs_is_not_held() {
    let (dir, ctx) = workspace(&[("main.rs", "fn main() {}\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &background("sleep 300")),
        call_turn("c1", "bash", &command("cat main.rs")),
        call_turn("c2", "bash", &command("head -n 1 main.rs")),
        call_turn("c3", "bash", &command("head -n 2 main.rs")),
        call_turn("s1", "stop", "{}"),
        text_turn("done"),
    ]);

    let seen = play(jobs_runner(model, &dir, 1), ctx.clone()).await;

    for call in ["c1", "c2", "c3"] {
        assert_eq!(seen.held(call), None, "{call}");
    }
    end_job(&ctx);
}

/// A slow command piped through `tail` shows nothing until it ends, so a kill
/// at a limit loses all of it. At the foreground budget it becomes the job
/// instead: nothing is lost, and `wait` returns what `tail` prints at the
/// end.
#[tokio::test]
async fn a_slow_command_piped_through_tail_loses_nothing() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let slow = format!("(echo early; {}) | tail -n 20", until_go("late"));
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &command(&slow)),
        call_turn("g1", "bash", &command("touch go")),
        call_turn("w1", "wait", "{}"),
        text_turn("done"),
    ]);

    let seen = play(jobs_runner(model, &dir, 1), ctx.clone()).await;

    let first = seen.result("b1");
    assert!(first.contains("still running as job 1"), "{first}");
    assert!(!first.contains("killed"), "{first}");
    let last = seen.result("w1");
    assert!(last.contains("early") && last.contains("late"), "{last}");
    end_job(&ctx);
}

/// The model answers while a job it never waited on runs: the answer is held
/// once with a note naming the job, and given again, it stands.
#[tokio::test]
async fn an_answer_with_a_job_running_is_held_once() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &background("sleep 300")),
        text_turn("The server is up."),
        text_turn("The server is up, and I left it running."),
    ]);

    let seen = play(jobs_runner(model, &dir, 1), ctx.clone()).await;

    assert_eq!(seen.nudged(NudgeKind::JobRunning), 1);
    let note = &seen.nudges[0].1;
    assert!(
        note.contains("Job 1") && note.contains("`wait`") && note.contains("`stop`"),
        "{note}"
    );
    let answer = seen
        .messages
        .iter()
        .rev()
        .find(|message| message.role == Role::Assistant)
        .map(Message::text_content)
        .expect("an answer");
    assert_eq!(answer, "The server is up, and I left it running.");
    // The model's choice stands: the job is still the session's.
    let board = JobBoard::existing(&ctx.session_state).expect("a board");
    assert!(board.running().is_some());
    end_job(&ctx);
}

/// A job that ended while the model looked elsewhere, and that it never waited
/// on, is told to it before it answers: how it ended, and the end of its
/// output.
#[tokio::test]
async fn a_job_that_ended_unwaited_is_reported_in_the_next_request() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &background(&until_go("migrated-ok"))),
        call_turn("g1", "bash", &command("touch go")),
        call_turn("s1", "bash", &command("sleep 1")),
        text_turn("All done."),
        text_turn("All done: it migrated."),
    ]);
    let requests = model.requests.clone();

    let seen = play(jobs_runner(model, &dir, 10), ctx.clone()).await;

    assert_eq!(seen.nudged(NudgeKind::JobEnded), 1);
    let news = seen
        .nudges
        .iter()
        .find(|(kind, _)| *kind == NudgeKind::JobEnded)
        .map(|(_, text)| text.clone())
        .expect("the news");
    assert!(
        news.contains("Job 1")
            && news.contains("exited with code 0")
            && news.contains("migrated-ok"),
        "{news}"
    );
    // The request after the news carries it, and said once.
    let last = requests.lock().unwrap().last().cloned().expect("a request");
    let carried = last
        .messages
        .iter()
        .filter(|message| message.text_content().contains("migrated-ok"))
        .count();
    assert!(carried >= 1, "the request has the news");
    assert_eq!(seen.nudged(NudgeKind::JobRunning), 0);
}

/// Run one leaves a job running, and the test ends it between the runs: the
/// session now holds news of a job no one in the next run asked for.
async fn leave_a_job_that_ends_between_runs(dir: &tempfile::TempDir, ctx: &CapabilityContext) {
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &background(&until_go("migrated-ok"))),
        text_turn("Started it."),
        text_turn("Started it, and I am done."),
    ]);
    let first = play(jobs_runner(model, dir, 10), ctx.clone()).await;
    assert_eq!(first.nudged(NudgeKind::JobRunning), 1, "the job was left");
    std::fs::write(dir.path().join("go"), "").expect("the job may end");
    let board = JobBoard::existing(&ctx.session_state).expect("a board");
    for _ in 0..500 {
        if board.ended() == 1 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the job never ended");
}

/// The news of a job reaches the model only in the run that started it. A
/// later run that answers is not reopened for it, and sees nothing of it in
/// any message: the trace records that lulu knew.
#[tokio::test]
async fn a_job_an_earlier_run_started_is_no_news_to_a_later_answer() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    leave_a_job_that_ends_between_runs(&dir, &ctx).await;

    let model = ScriptedModel::new(vec![text_turn("Nothing to do.")]);
    let requests = model.requests.clone();
    let seen = play(jobs_runner(model, &dir, 10), ctx.clone()).await;

    assert_eq!(requests.lock().unwrap().len(), 1, "answered at once");
    assert_eq!(seen.nudged(NudgeKind::JobEnded), 0);
    assert_eq!(seen.nudged(NudgeKind::JobEndedEarlier), 1);
    let noted = seen
        .nudges
        .iter()
        .find(|(kind, _)| *kind == NudgeKind::JobEndedEarlier)
        .map(|(_, text)| text.as_str())
        .expect("the trace has it");
    assert!(
        noted.contains("Job 1") && noted.contains("migrated-ok"),
        "{noted}"
    );
    for request in requests.lock().unwrap().iter() {
        for message in &request.messages {
            assert!(
                !message.text_content().contains("Job 1"),
                "the model was told: {message:?}"
            );
        }
    }
    for message in &seen.messages {
        assert!(!message.text_content().contains("Job 1"), "{message:?}");
    }
    // What the log gets of it names the job and holds none of its output.
    let ended = JobBoard::existing(&ctx.session_state)
        .and_then(|board| board.last_finished())
        .expect("the job ended");
    let logged = job_news::ended_log(std::slice::from_ref(&ended));
    assert_eq!(
        logged,
        format!(
            "Job 1 (`{}`) exited with code 0 after {}s; noted, the model is not told.",
            ended.command,
            ended.elapsed.as_secs()
        ),
        "the id, the command and the end, and no line of its output"
    );
    assert!(
        !ended.tail(5).is_empty(),
        "it wrote something the log leaves out"
    );
}

/// The same after a batch of tool calls, the other place news is said.
#[tokio::test]
async fn a_job_an_earlier_run_started_is_no_news_after_a_tool_call_either() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    leave_a_job_that_ends_between_runs(&dir, &ctx).await;

    let model = ScriptedModel::new(vec![
        call_turn("c1", "bash", &command("echo hello")),
        text_turn("Said hello."),
    ]);
    let requests = model.requests.clone();
    let seen = play(jobs_runner(model, &dir, 10), ctx.clone()).await;

    assert_eq!(requests.lock().unwrap().len(), 2, "no request was added");
    assert_eq!(seen.nudged(NudgeKind::JobEnded), 0);
    assert_eq!(seen.nudged(NudgeKind::JobEndedEarlier), 1);
    for request in requests.lock().unwrap().iter() {
        for message in &request.messages {
            assert!(
                !message.text_content().contains("Job 1"),
                "the model was told: {message:?}"
            );
        }
    }
}

/// A `wait` in the later run still gives the earlier job's result: the model
/// asked.
#[tokio::test]
async fn wait_in_a_later_run_still_gives_an_earlier_jobs_result() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    leave_a_job_that_ends_between_runs(&dir, &ctx).await;

    let model = ScriptedModel::new(vec![
        call_turn("w1", "wait", "{}"),
        text_turn("It migrated."),
    ]);
    let seen = play(jobs_runner(model, &dir, 10), ctx.clone()).await;

    let result = seen.result("w1");
    assert!(
        result.contains("job 1 ended") && result.contains("migrated-ok"),
        "{result}"
    );
    assert_eq!(seen.nudged(NudgeKind::JobEnded), 0);
}

/// A job an earlier run left running does not hold a later run's answer: the
/// model of this run never started it.
#[tokio::test]
async fn a_job_an_earlier_run_left_running_does_not_hold_a_later_answer() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let first = ScriptedModel::new(vec![
        call_turn("b1", "bash", &background("sleep 300")),
        text_turn("Started it."),
        text_turn("Started it, and I am done."),
    ]);
    let seen = play(jobs_runner(first, &dir, 1), ctx.clone()).await;
    assert_eq!(seen.nudged(NudgeKind::JobRunning), 1);

    let second = ScriptedModel::new(vec![text_turn("Nothing to do.")]);
    let requests = second.requests.clone();
    let seen = play(jobs_runner(second, &dir, 1), ctx.clone()).await;

    assert_eq!(requests.lock().unwrap().len(), 1);
    assert_eq!(seen.nudged(NudgeKind::JobRunning), 0);
    end_job(&ctx);
}

/// A job that ends is a change in the world: a call the repeat guard would
/// have refused a third time runs again, since what it reads may have
/// changed. (Its start is no change.)
#[tokio::test]
async fn a_job_ending_lets_a_read_run_again() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &background("sleep 4")),
        call_turn("r1", "read", &read_args("notes.md")),
        call_turn("r2", "read", &read_args("notes.md")),
        call_turn("w1", "wait", "{}"),
        call_turn("r3", "read", &read_args("notes.md")),
        text_turn("done"),
    ]);

    // `wait` blocks until the job ends, which is well inside its cap.
    let seen = play(jobs_runner(model, &dir, 20), ctx.clone()).await;

    assert!(repeated(seen.result("r2")), "{}", seen.result("r2"));
    assert!(
        seen.result("w1").contains("job 1 ended"),
        "{}",
        seen.result("w1")
    );
    assert!(
        seen.result("r3").contains("alpha-marker") && !repeated(seen.result("r3")),
        "{}",
        seen.result("r3")
    );
}

/// A one-shot run ends the process with the turn: the model's answer is held
/// once for the job it left, and when it stands, the job is stopped with a
/// notice.
#[tokio::test]
async fn a_one_shot_run_stops_the_job_it_ends_with() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    JobBoard::of(&ctx.session_state).set_one_shot();
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &background("sleep 300")),
        text_turn("Started it."),
        text_turn("Started it, and I am done."),
    ]);

    let seen = play(jobs_runner(model, &dir, 1), ctx.clone()).await;

    // The hold, and the notice that the run stopped the job (its own kind).
    assert_eq!(seen.nudged(NudgeKind::JobRunning), 1);
    assert_eq!(seen.nudged(NudgeKind::JobStopped), 1);
    let stopped = seen
        .nudges
        .iter()
        .find(|(kind, _)| *kind == NudgeKind::JobStopped)
        .map(|(_, text)| text.as_str())
        .expect("the notice");
    assert!(
        stopped.contains("job 1") && stopped.contains("stopped"),
        "{stopped}"
    );
    let board = JobBoard::existing(&ctx.session_state).expect("a board");
    assert!(board.running().is_none());
}

/// A workspace whose `bin/cargo` is a test run that waits for the file `go`
/// and then exits with `exit`, so that `cargo test` outlives its foreground
/// budget and becomes the job without a clock deciding anything.
#[cfg(unix)]
fn workspace_with_a_slow_cargo(exit: i32) -> (tempfile::TempDir, CapabilityContext) {
    use std::os::unix::fs::PermissionsExt;
    let (dir, ctx) = workspace(&[("app.txt", "version one\n")]);
    std::fs::create_dir(dir.path().join("bin")).unwrap();
    let cargo = dir.path().join("bin/cargo");
    let outcome = if exit == 0 {
        "test result: ok. 3 passed; 0 failed"
    } else {
        "test result: FAILED. 2 passed; 1 failed"
    };
    std::fs::write(
        &cargo,
        format!(
            "#!/bin/sh\nwhile [ ! -f go ]; do sleep 0.1; done\necho '{outcome}'\nexit {exit}\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).unwrap();
    (dir, ctx)
}

#[cfg(unix)]
fn edit_args(path: &str, old: &str, new: &str) -> String {
    serde_json::json!({ "path": path, "old_str": old, "new_str": new }).to_string()
}

/// The check the model made ran as a job and passed: "the tests pass" is its
/// answer, and it stands. The call that started the job checked nothing, and
/// did not fail either; the `wait` that saw it end is the end of `cargo
/// test`, which grounding reads as the run it is.
#[cfg(unix)]
#[tokio::test]
async fn a_test_run_that_became_a_job_and_passed_backs_the_answer() {
    let (dir, ctx) = workspace_with_a_slow_cargo(0);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("app.txt")),
        call_turn("e1", "edit", &edit_args("app.txt", "one", "two")),
        call_turn("c1", "bash", &command("PATH=\"$PWD/bin:$PATH\" cargo test")),
        call_turn("g1", "bash", &command("touch go")),
        call_turn("w1", "wait", "{}"),
        text_turn("The tests pass."),
    ]);
    let requests = model.requests.clone();

    let seen = play(jobs_runner(model, &dir, 1), ctx.clone()).await;

    assert!(
        seen.result("c1").contains("still running as job 1"),
        "{}",
        seen.result("c1")
    );
    let ended = seen.result("w1");
    assert!(
        ended.contains("\"exit\":0") && ended.contains("cargo test"),
        "{ended}"
    );
    let answer = seen
        .messages
        .iter()
        .rev()
        .find(|message| message.role == Role::Assistant)
        .map(Message::text_content)
        .expect("an answer");
    assert_eq!(answer, "The tests pass.", "no veto: it stands");
    assert_eq!(requests.lock().unwrap().len(), 6, "no request to redo it");
    end_job(&ctx);
}

/// A line the model sent to the background itself (`cargo test > log 2>&1 &`)
/// ends its shell with an exit 0 and leaves the tests running as the job: that
/// 0 is no pass. "The tests pass" is not backed until a `wait` sees the run
/// end, and then it is the end of `cargo test` that decides.
#[cfg(unix)]
#[tokio::test]
async fn a_test_run_sent_to_the_background_is_not_a_pass() {
    let (dir, ctx) = workspace_with_a_slow_cargo(101);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("app.txt")),
        call_turn("e1", "edit", &edit_args("app.txt", "one", "two")),
        call_turn(
            "c1",
            "bash",
            &command("PATH=\"$PWD/bin:$PATH\" cargo test > test.log 2>&1 &"),
        ),
        text_turn("The tests pass."),
        text_turn("The tests pass."),
        text_turn("The tests were started and have not ended."),
    ]);
    let requests = model.requests.clone();

    let seen = play(jobs_runner(model, &dir, 1), ctx.clone()).await;

    let started = seen.result("c1");
    assert!(
        started.contains("\"exit\":0") && started.contains("\"job\":1"),
        "the shell that started it ended with 0: {started}"
    );
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 6, "the second answer was sent back once");
    let sent_back: Vec<String> = requests
        .last()
        .expect("a request")
        .messages
        .iter()
        .filter(|message| message.role == Role::User)
        .map(Message::text_content)
        .collect();
    assert!(
        sent_back
            .iter()
            .any(|text| text.contains("nothing was run after your last change")),
        "the start of the tests is no run of them: {sent_back:?}"
    );
    end_job(&ctx);
}

/// The same run failed: the exit of the job feeds the check's failure, so
/// "the tests pass" is sent back with that failure, as it is for a command
/// that failed in the foreground.
#[cfg(unix)]
#[tokio::test]
async fn a_test_run_that_became_a_job_and_failed_is_a_failed_check() {
    let (dir, ctx) = workspace_with_a_slow_cargo(101);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("app.txt")),
        call_turn("e1", "edit", &edit_args("app.txt", "one", "two")),
        call_turn("c1", "bash", &command("PATH=\"$PWD/bin:$PATH\" cargo test")),
        call_turn("g1", "bash", &command("touch go")),
        call_turn("w1", "wait", "{}"),
        text_turn("The tests pass."),
        text_turn("The test run failed with exit 101; I did not fix it."),
    ]);
    let requests = model.requests.clone();

    let seen = play(jobs_runner(model, &dir, 1), ctx.clone()).await;

    assert!(
        seen.result("w1").contains("\"exit\":101"),
        "{}",
        seen.result("w1")
    );
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 7, "the answer was sent back once");
    let sent_back: Vec<String> = requests[6]
        .messages
        .iter()
        .filter(|message| message.role == Role::User)
        .map(Message::text_content)
        .collect();
    assert!(
        sent_back
            .iter()
            .any(|text| text.contains("failed with exit 101")),
        "{sent_back:?}"
    );
    end_job(&ctx);
}

/// `wait` is the call a running job asks for again and again. With no job
/// there is nothing to block on, and calling it over and over is a repeat
/// like any other.
#[tokio::test]
async fn wait_with_no_job_running_is_a_repeat_the_second_time() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("w1", "wait", "{}"),
        call_turn("w2", "wait", "{}"),
        call_turn("w3", "wait", "{}"),
        text_turn("There is no job."),
    ]);

    let seen = play(jobs_runner(model, &dir, 1), ctx.clone()).await;

    assert!(seen.result("w1").contains("no job is running"));
    assert_eq!(seen.held("w1"), None);
    for call in ["w2", "w3"] {
        assert_eq!(seen.held(call), Some(Held::Repeated), "{call}");
    }
}

/// A command that ended and left a process behind has its own exit and says
/// `job`: it is no status of a running job, and what it changed counts.
#[tokio::test]
async fn a_command_that_ended_and_left_a_job_is_a_change_of_the_world() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("notes.md")),
        call_turn("r2", "read", &read_args("notes.md")),
        // It ends at once, writes a file and leaves a process in its group.
        call_turn(
            "b1",
            "bash",
            &command("echo changed > notes.md; sleep 300 > /dev/null 2>&1 &"),
        ),
        call_turn("r3", "read", &read_args("notes.md")),
        call_turn("s1", "stop", "{}"),
        text_turn("done"),
    ]);

    let seen = play(jobs_runner(model, &dir, 5), ctx.clone()).await;

    assert!(repeated(seen.result("r2")), "{}", seen.result("r2"));
    assert!(
        seen.result("b1").contains("\"exit\":0") && seen.result("b1").contains("\"job\":1"),
        "{}",
        seen.result("b1")
    );
    assert!(
        seen.result("r3").contains("changed") && !repeated(seen.result("r3")),
        "the file the command wrote is read again: {}",
        seen.result("r3")
    );
    end_job(&ctx);
}

/// The `read` tool is a poll as the shell is: the third read of the job's log
/// while it runs is held and sent to `wait`.
#[tokio::test]
async fn reading_the_jobs_log_with_the_read_tool_is_held_and_sent_to_wait() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let job = format!("(echo started; {}) > build.log 2>&1", until_go("compiled"));
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &background(&job)),
        call_turn("p1", "read", &read_args("build.log")),
        call_turn("p2", "bash", &command("tail -n 5 build.log")),
        call_turn("p3", "read", &read_args("build.log")),
        call_turn("g1", "bash", &command("touch go")),
        call_turn("w1", "wait", "{}"),
        text_turn("It compiled."),
    ]);

    let seen = play(jobs_runner(model, &dir, 2), ctx.clone()).await;

    assert_eq!(seen.held("p1"), None, "{}", seen.result("p1"));
    assert_eq!(seen.held("p2"), None);
    assert_eq!(
        seen.held("p3"),
        Some(Held::PollingJob),
        "{}",
        seen.result("p3")
    );
    assert!(seen.result("p3").contains("Call `wait`"));
    assert!(
        seen.result("w1").contains("job 1 ended"),
        "{}",
        seen.result("w1")
    );
    end_job(&ctx);
}

/// Stopping a turn ends the job it started, with the whole process group:
/// the abort drops the run loop, whose teardown kills it before the
/// cancellation settles.
#[tokio::test]
async fn stopping_a_turn_ends_the_job_it_started() {
    use capabilities_core::process::group_alive;
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    // The shell leads its group: `$$` is the group's id. The background
    // grace is 2 s, so the stop is made on the second request, which hangs.
    let job = "echo $$ > group; sleep 300 & sleep 300";
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &background(job)),
        text_turn("never streamed"),
    ])
    .hanging(&[1]);
    let (mut rx, handle) = jobs_runner(model, &dir, 1).run_stream(ctx.clone(), "go", vec![]);
    loop {
        match rx.recv().await {
            Some(RunEvent::ToolEnd {
                call_id, result, ..
            }) if call_id == "b1" => {
                assert!(result.contains("job 1"), "{result}");
                break;
            }
            Some(_) => {}
            None => panic!("the run ended before the job started"),
        }
    }
    let group: i32 = std::fs::read_to_string(dir.path().join("group"))
        .expect("the job wrote its group")
        .trim()
        .parse()
        .expect("a group id");
    assert!(group_alive(group), "the job runs");
    let board = JobBoard::existing(&ctx.session_state).expect("a board");
    assert!(board.running().is_some());

    handle.abort();
    let _ = handle.await;
    ctx.cleanup_tracker().wait().await;

    assert!(board.running().is_none(), "the job ended with its turn");
    for _ in 0..200 {
        if !group_alive(group) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(!group_alive(group), "its whole group is gone");
    let news = board.take_news(&["any".to_string()]);
    assert!(
        news.own.is_empty() && news.other.is_empty(),
        "its end is no news"
    );
    assert!(board.take_result().is_none(), "and no `wait` result");
}
