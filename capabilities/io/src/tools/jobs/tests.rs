//! The job model end to end through the tools' own runs: a command that
//! outlives its foreground budget, `background`, `wait`, `stop`, and what a
//! cancel, a session's end and a shell's `&` do to what they started.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use capabilities_core::jobs::{JobBoard, JobOrigin};
use capabilities_core::ToolCode;

use super::*;
use crate::state::Timing;
use crate::tools::bash::{run_bash, Mode};

/// A session with its own workspace and a short foreground budget.
struct Env {
    dir: tempfile::TempDir,
    inner: Arc<Inner>,
    ctx: CapabilityContext,
}

impl Env {
    /// The soft limit, the background grace and the hard limit, in
    /// milliseconds. A command a test wants to outlive its budget sleeps for
    /// half a minute and is stopped at the end of the test.
    fn new(soft: u64, grace: u64, hard: u64) -> Self {
        let dir = tempfile::tempdir().expect("temp workspace");
        let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
        inner.set_timing(Timing {
            soft: Duration::from_millis(soft),
            grace: Duration::from_millis(grace),
            hard: Duration::from_millis(hard),
        });
        Self {
            dir,
            inner,
            ctx: CapabilityContext::detached(),
        }
    }

    async fn bash(&self, command: &str) -> ToolResponse<BashData> {
        run_bash(
            &self.inner,
            &self.ctx,
            command.to_string(),
            Mode::Model { background: false },
        )
        .await
    }

    async fn background(&self, command: &str) -> ToolResponse<BashData> {
        run_bash(
            &self.inner,
            &self.ctx,
            command.to_string(),
            Mode::Model { background: true },
        )
        .await
    }

    async fn wait(&self) -> ToolResponse<BashData> {
        run_wait(&self.inner, &self.ctx).await
    }

    async fn stop(&self) -> ToolResponse<BashData> {
        run_stop(&self.inner, &self.ctx).await
    }

    fn board(&self) -> Arc<JobBoard> {
        JobBoard::of(&self.ctx.session_state)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Let the command waiting for `trigger` go on.
    fn go(&self, trigger: &str) {
        std::fs::write(self.path(trigger), "").expect("the trigger file");
    }

    /// Wait for `count` jobs to have ended, ten seconds at most.
    async fn jobs_ended(&self, count: u64) {
        for _ in 0..400 {
            if self.board().ended() >= count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("{count} job(s) never ended");
    }

    /// The pid a command wrote to `name`, once it has.
    async fn pid(&self, name: &str) -> i32 {
        for _ in 0..200 {
            if let Ok(text) = std::fs::read_to_string(self.path(name)) {
                if let Ok(pid) = text.trim().parse() {
                    return pid;
                }
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("{name} never got a pid");
    }
}

/// Whether process `pid` runs: a zombie waiting to be reaped does not.
fn runs(pid: i32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => {
            stat.rsplit_once(')')
                .and_then(|(_, rest)| rest.split_whitespace().next())
                != Some("Z")
        }
        Err(_) => std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success()),
    }
}

/// Wait for `pid` to be gone, a few seconds at most.
async fn gone(pid: i32) -> bool {
    for _ in 0..200 {
        if !runs(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    false
}

/// A command that runs until the file `trigger` exists in the workspace, and
/// then writes `line`: what ends it is a step of the test, and no clock.
fn until(trigger: &str, line: &str) -> String {
    format!("while [ ! -f {trigger} ]; do sleep 0.05; done; echo {line}")
}

fn data(response: &ToolResponse<BashData>) -> &BashData {
    response.data.as_ref().expect("the result has data")
}

/// `wait` until the job ends, the way a model does: a call at a time.
async fn wait_to_the_end(env: &Env) -> ToolResponse<BashData> {
    for _ in 0..100 {
        let response = env.wait().await;
        if data(&response).job.is_none() {
            return response;
        }
    }
    panic!("the job did not end");
}

#[tokio::test]
async fn a_command_that_ends_in_its_budget_is_a_plain_result() {
    let env = Env::new(5_000, 5_000, 20_000);
    let out = env.bash("echo hi").await;
    assert_eq!(out.code, ToolCode::Ok, "{out:?}");
    assert_eq!(data(&out).exit, Some(0));
    assert_eq!(data(&out).job, None);
    assert!(env.board().running().is_none());
}

#[tokio::test]
async fn a_fast_command_and_a_failure_to_start_come_back_in_a_background_call() {
    let env = Env::new(5_000, 5_000, 20_000);
    let fast = env.background("echo done-fast").await;
    assert_eq!(fast.code, ToolCode::Ok, "{fast:?}");
    assert_eq!(data(&fast).job, None, "it ended in the grace: no job");
    assert!(data(&fast).output.contains("done-fast"));
    let failing = env.background("nosuchprogram_xyz").await;
    assert_eq!(failing.code, ToolCode::Error, "{failing:?}");
    assert_eq!(data(&failing).exit, Some(127));
    assert!(env.board().running().is_none());
}

#[tokio::test]
async fn a_command_past_its_budget_carries_on_as_a_job_and_wait_gives_its_result() {
    let env = Env::new(1_000, 150, 20_000);
    let started = env
        .bash(&format!("echo first; {}; exit 4", until("go", "last")))
        .await;
    assert_eq!(started.code, ToolCode::Ok, "{started:?}");
    let first = data(&started);
    assert_eq!(first.job, Some(1));
    assert_eq!(first.exit, None, "no exit code while it runs");
    assert!(first.output.contains("first"), "{}", first.output);
    assert!(
        started.summary.starts_with("still running as job 1"),
        "{}",
        started.summary
    );
    assert!(first
        .notes
        .iter()
        .any(|n| n.contains("`wait`") && n.contains("`stop`")));
    let info = env.board().running().expect("the job runs");
    assert_eq!(info.origin, JobOrigin::SoftLimit);

    env.go("go");
    let ended = wait_to_the_end(&env).await;
    assert_eq!(
        ended.code,
        ToolCode::Error,
        "a non-zero exit is an error: {ended:?}"
    );
    let last = data(&ended);
    assert_eq!(last.exit, Some(4));
    assert!(
        last.command
            .as_deref()
            .is_some_and(|c| c.contains("echo first")),
        "the result says which command it is the end of: {:?}",
        last.command
    );
    assert!(
        last.output.contains("first") && last.output.contains("last"),
        "{}",
        last.output
    );
    assert!(
        !last.output.contains("__LULU"),
        "the wrapper's lines are not shown"
    );
    assert!(
        ended.summary.starts_with("job 1 ended"),
        "{}",
        ended.summary
    );
    assert!(env.board().running().is_none());
    // The result was given: a second `wait` has no job to wait for.
    let again = env.wait().await;
    assert_eq!(again.summary, "no job is running");
}

#[tokio::test]
async fn background_returns_after_the_grace_with_the_job() {
    let env = Env::new(20_000, 200, 20_000);
    let began = Instant::now();
    let out = env.background("echo up; sleep 30").await;
    assert!(
        began.elapsed() < Duration::from_secs(10),
        "the grace, not the soft limit"
    );
    assert_eq!(data(&out).job, Some(1), "{out:?}");
    assert!(data(&out).output.contains("up"));
    assert_eq!(
        env.board().running().expect("running").origin,
        JobOrigin::Explicit
    );
    env.stop().await;
}

#[tokio::test]
async fn wait_gives_the_new_output_and_does_not_stop_the_job() {
    let env = Env::new(1_000, 150, 20_000);
    let started = env
        .bash(&format!("echo one; {}; sleep 30", until("go", "two")))
        .await;
    assert!(data(&started).output.contains("one"));
    env.go("go");
    let mut seen = String::new();
    for _ in 0..30 {
        let waited = env.wait().await;
        assert_eq!(waited.code, ToolCode::Ok, "{waited:?}");
        assert_eq!(data(&waited).job, Some(1), "still running");
        assert!(data(&waited).command.is_some(), "{waited:?}");
        assert!(
            waited.summary.contains("still running as job 1"),
            "{}",
            waited.summary
        );
        seen.push_str(&data(&waited).output);
        if seen.contains("two") {
            break;
        }
    }
    assert!(seen.contains("two"), "{seen}");
    assert!(!seen.contains("one"), "only what is new comes back: {seen}");
    assert!(env.board().running().is_some(), "wait does not kill");
    env.stop().await;
}

/// What a `wait` reports while it blocks (`ToolProgress`), from the end of
/// what the model has seen: a line the job writes during the wait is heard
/// before the call returns, and the next call does not say it again.
#[tokio::test]
async fn wait_reports_the_jobs_lines_as_they_come_and_never_twice() {
    let env = Env::new(30_000, 150, 60_000);
    let started = env
        .background(&format!(
            "echo before; {}; {}; sleep 30",
            until("one", "first"),
            until("two", "second")
        ))
        .await;
    assert_eq!(data(&started).job, Some(1), "{started:?}");
    assert!(data(&started).output.contains("before"));

    let (progress, mut chunks) = capabilities_core::ToolProgress::channel();
    let mut ctx = CapabilityContext::detached();
    ctx.session_state = env.ctx.session_state.clone();
    ctx.tool_progress = Some(progress);
    // A short wait: the cap is the soft limit.
    env.inner.set_timing(Timing {
        soft: Duration::from_millis(1_500),
        grace: Duration::from_millis(150),
        hard: Duration::from_millis(60_000),
    });
    let inner = env.inner.clone();
    let call = tokio::spawn(async move { run_wait(&inner, &ctx).await });
    env.go("one");
    let mut heard = String::new();
    while !heard.contains("first") {
        let chunk = tokio::time::timeout(Duration::from_secs(10), chunks.recv())
            .await
            .expect("the line arrives while the call waits")
            .expect("the channel stays open while the call waits");
        heard.push_str(&chunk.text);
    }
    assert!(!call.is_finished(), "reported before the call returned");
    assert!(!heard.contains("before"), "the model saw it already");
    let waited = call.await.unwrap();
    while let Ok(chunk) = chunks.try_recv() {
        heard.push_str(&chunk.text);
    }
    assert_eq!(heard, "first\n", "once, whole lines, no wrapper lines");
    assert_eq!(data(&waited).of_job, Some(1));
    assert!(data(&waited).output.contains("first"), "{waited:?}");

    // The next wait starts after what that one gave.
    let (progress, mut chunks) = capabilities_core::ToolProgress::channel();
    let mut ctx = CapabilityContext::detached();
    ctx.session_state = env.ctx.session_state.clone();
    ctx.tool_progress = Some(progress);
    let inner = env.inner.clone();
    let call = tokio::spawn(async move { run_wait(&inner, &ctx).await });
    env.go("two");
    let waited = call.await.unwrap();
    let mut heard = String::new();
    while let Ok(chunk) = chunks.try_recv() {
        heard.push_str(&chunk.text);
    }
    assert_eq!(heard, "second\n", "{heard:?}");
    assert!(data(&waited).output.contains("second"));
    assert!(!data(&waited).output.contains("first"));
    env.stop().await;
}

/// The number of the job a `wait` or a `stop` is about rides on its result,
/// whether the job ended, still runs or was stopped: the frontends link the
/// step to the one that started it by it.
#[tokio::test]
async fn wait_and_stop_results_say_which_job_they_are_about() {
    let env = Env::new(1_000, 150, 20_000);
    let started = env
        .background(&format!("{}; exit 0", until("go", "done")))
        .await;
    assert_eq!(data(&started).job, Some(1));
    assert_eq!(
        data(&started).of_job,
        None,
        "a `bash` result is not about a job"
    );
    let running = env.wait().await;
    assert_eq!(data(&running).job, Some(1));
    assert_eq!(data(&running).of_job, Some(1));
    env.go("go");
    let ended = wait_to_the_end(&env).await;
    assert_eq!(data(&ended).of_job, Some(1));
    assert_eq!(
        data(&ended).job,
        None,
        "an ended job's result carries no `job`"
    );

    let second = env.background("sleep 30").await;
    assert_eq!(data(&second).job, Some(2));
    let stopped = env.stop().await;
    assert_eq!(data(&stopped).of_job, Some(2), "{stopped:?}");
    assert_eq!(data(&stopped).job, None);
    assert_eq!(data(&stopped).command.as_deref(), Some("sleep 30"));
}

#[tokio::test]
async fn stop_kills_a_server_and_everything_it_started() {
    let env = Env::new(300, 150, 20_000);
    let started = env
        .bash("(sleep 300 & echo $! > child.pid; wait) & echo $! > shell.pid; echo listening; wait")
        .await;
    assert_eq!(data(&started).job, Some(1), "{started:?}");
    let child = env.pid("child.pid").await;
    assert!(runs(child));
    let stopped = env.stop().await;
    assert_eq!(stopped.code, ToolCode::Ok, "{stopped:?}");
    assert!(
        stopped.summary.starts_with("stopped job 1"),
        "{}",
        stopped.summary
    );
    assert!(data(&stopped).output.contains("listening"));
    assert!(
        data(&stopped)
            .command
            .as_deref()
            .is_some_and(|c| c.contains("listening")),
        "{stopped:?}"
    );
    assert_eq!(data(&stopped).exit, None, "a stopped job has no exit code");
    assert!(
        data(&stopped).notes.iter().any(|n| n.contains("setsid")),
        "what `stop` cannot reach is said: {:?}",
        data(&stopped).notes
    );
    assert!(gone(child).await, "the grandchild outlived `stop`");
    assert!(env.board().running().is_none());
    // Nothing is left to stop or to wait for.
    assert_eq!(env.stop().await.summary, "no job is running");
}

#[tokio::test]
async fn a_cancelled_call_kills_the_whole_process_group() {
    let env = Env::new(20_000, 20_000, 60_000);
    let call = env.bash("sleep 300 & echo $! > child.pid; wait");
    // The call is dropped while its command runs, as a cancel does.
    let cut = tokio::time::timeout(Duration::from_millis(600), call).await;
    assert!(cut.is_err(), "the call was still running");
    let child = env.pid("child.pid").await;
    assert!(
        gone(child).await,
        "the grandchild outlived the cancelled call"
    );
    assert!(env.board().running().is_none());
}

#[tokio::test]
async fn a_session_that_ends_kills_its_job() {
    let env = Env::new(300, 150, 20_000);
    let started = env.bash("sleep 300 & echo $! > child.pid; wait").await;
    assert_eq!(data(&started).job, Some(1), "{started:?}");
    let child = env.pid("child.pid").await;
    assert!(runs(child));
    // The session's state is dropped (a session boundary): the job goes with it.
    let Env { ctx, inner, dir } = env;
    drop(ctx);
    assert!(gone(child).await, "the job outlived its session");
    drop((inner, dir));
}

#[tokio::test]
async fn a_job_that_ends_later_does_not_move_the_working_directory() {
    let env = Env::new(300, 150, 20_000);
    std::fs::create_dir(env.path("sub")).unwrap();
    let started = env
        .bash(&format!("cd sub; echo moved; {}", until("../go", "done")))
        .await;
    assert_eq!(data(&started).job, Some(1), "{started:?}");
    // While the job runs, another command sees the folder the shell was in
    // before it, and after it ends the folder is still that one.
    let before = env.bash("basename \"$(pwd)\"").await;
    let root = env
        .dir
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert_eq!(data(&before).output.trim(), root);
    env.go("go");
    let ended = wait_to_the_end(&env).await;
    assert_eq!(data(&ended).exit, Some(0), "{ended:?}");
    let after = env.bash("basename \"$(pwd)\"").await;
    assert_eq!(data(&after).output.trim(), root, "{after:?}");
}

#[tokio::test]
async fn a_second_command_past_its_budget_stays_in_the_foreground_and_names_the_job() {
    let env = Env::new(300, 150, 20_000);
    let first = env.bash("echo one; sleep 30").await;
    assert_eq!(data(&first).job, Some(1), "{first:?}");
    // Past the soft limit, with a job running: it stays foreground, and ends.
    let second = env.bash("echo two; sleep 1; echo ended").await;
    assert_eq!(second.code, ToolCode::Ok, "{second:?}");
    assert_eq!(data(&second).job, None);
    assert!(data(&second).output.contains("ended"));
    assert!(
        data(&second)
            .notes
            .iter()
            .any(|n| n.contains("Job 1") && n.contains("`wait`") && n.contains("`stop`")),
        "{:?}",
        data(&second).notes
    );
    assert_eq!(env.board().running().expect("job 1 still runs").id, 1);
    env.stop().await;
}

#[tokio::test]
async fn a_command_that_cannot_become_a_job_is_killed_at_the_hard_limit_with_its_output() {
    // The hard limit is short here: the second command is killed at it.
    let env = Env::new(300, 150, 3_000);
    let first = env.bash("echo one; sleep 30").await;
    assert_eq!(data(&first).job, Some(1), "{first:?}");
    let second = env.bash("echo partial; sleep 30").await;
    assert_eq!(second.code, ToolCode::Error, "{second:?}");
    assert_eq!(second.summary, "killed at the 3s limit");
    assert!(data(&second).output.contains("partial"));
    let error = second.error.as_deref().unwrap();
    assert!(
        error.contains("Job 1") && error.contains("`stop`"),
        "{error}"
    );
    assert_eq!(env.board().running().expect("job 1 still runs").id, 1);
    env.stop().await;
}

#[tokio::test]
async fn a_second_background_command_is_refused_at_once_naming_the_job() {
    let env = Env::new(300, 150, 20_000);
    let first = env.background("echo one; sleep 30").await;
    assert_eq!(data(&first).job, Some(1), "{first:?}");
    let began = Instant::now();
    let second = env.background("echo second > second.txt; sleep 30").await;
    assert!(
        began.elapsed() < Duration::from_secs(1),
        "refused, not waited for"
    );
    assert_eq!(second.code, ToolCode::Error, "{second:?}");
    let error = second.error.as_deref().expect("an error");
    assert!(
        error.contains("Job 1") && error.contains("`wait`") && error.contains("`stop`"),
        "{error}"
    );
    assert!(
        !env.path("second.txt").exists(),
        "it was not started, not even for a moment"
    );
    assert_eq!(env.board().running().expect("job 1 still runs").id, 1);
    env.stop().await;
}

#[tokio::test]
async fn the_same_command_sent_again_is_the_job_not_a_second_run() {
    let env = Env::new(300, 150, 20_000);
    let first = env.bash("echo run-marker >> runs.log; sleep 30").await;
    assert_eq!(data(&first).job, Some(1), "{first:?}");
    let again = env
        .bash("echo run-marker >> runs.log; sleep 30 | tail -n 5")
        .await;
    assert_eq!(data(&again).job, Some(1), "{again:?}");
    assert!(data(&again).again, "it says it is a repeat: {again:?}");
    assert!(!data(&first).again, "the start does not: {first:?}");
    assert!(
        data(&again)
            .notes
            .iter()
            .any(|n| n.contains("Not started again")),
        "{:?}",
        data(&again).notes
    );
    let log = std::fs::read_to_string(env.path("runs.log")).unwrap();
    assert_eq!(log.matches("run-marker").count(), 1, "it ran once: {log}");
    // Another command is not that job.
    let other = env.bash("echo other").await;
    assert_eq!(data(&other).exit, Some(0));
    env.stop().await;
}

/// A later run that sends the job's command again, or waits on the job, is
/// interested in how it ends; the job stays the first run's.
#[tokio::test]
async fn a_later_run_that_asks_after_the_job_is_interested_in_it() {
    let env = Env::new(300, 150, 20_000);
    let mut first = env.ctx.clone();
    first.run_id = Arc::from("run-1");
    let started = run_bash(
        &env.inner,
        &first,
        "sleep 30; echo one".to_string(),
        Mode::Model { background: false },
    )
    .await;
    assert_eq!(data(&started).job, Some(1), "{started:?}");
    assert!(env.board().running().expect("a job").interested.is_empty());

    let mut again = env.ctx.clone();
    again.run_id = Arc::from("run-2");
    let repeat = run_bash(
        &env.inner,
        &again,
        "sleep 30; echo one".to_string(),
        Mode::Model { background: false },
    )
    .await;
    assert!(data(&repeat).again, "{repeat:?}");
    let mut waits = env.ctx.clone();
    waits.run_id = Arc::from("run-3");
    let waited = run_wait(&env.inner, &waits).await;
    assert_eq!(data(&waited).job, Some(1), "still running: {waited:?}");

    let job = env.board().running().expect("the job runs");
    assert_eq!(job.run_id, "run-1", "it stays the first run's");
    assert_eq!(job.interested, ["run-2", "run-3"]);
    assert_eq!(env.board().end_run("run-2").len(), 0);
    assert_eq!(env.board().end_run("run-1").len(), 1);
}

#[tokio::test]
async fn a_shell_that_leaves_a_process_behind_hands_it_over_as_the_job() {
    let env = Env::new(20_000, 5_000, 60_000);
    let began = Instant::now();
    let out = env
        .bash("(sleep 300) > run.log 2>&1 & echo $! > bg.pid; echo started")
        .await;
    assert!(
        began.elapsed() < Duration::from_secs(10),
        "it returns at once"
    );
    assert_eq!(out.code, ToolCode::Ok, "{out:?}");
    let result = data(&out);
    assert_eq!(result.exit, Some(0), "the shell's own result");
    assert!(result.output.contains("started"));
    assert_eq!(result.job, Some(1));
    assert!(result
        .notes
        .iter()
        .any(|n| n.contains("left a process running")));
    assert_eq!(
        env.board().running().expect("adopted").origin,
        JobOrigin::Adopted
    );
    let pid = env.pid("bg.pid").await;
    assert!(runs(pid));
    let stopped = env.stop().await;
    assert!(
        stopped.summary.starts_with("stopped job 1"),
        "{}",
        stopped.summary
    );
    assert!(gone(pid).await, "the adopted process outlived `stop`");
}

/// A job the user's stop killed has no result: `wait` says the stop ended it
/// (not that its result was given), and does not hand over an older, stale
/// result of the same command.
#[tokio::test]
async fn wait_after_a_stop_says_the_stop_ended_the_job_and_gives_no_older_result() {
    let env = Env::new(300, 150, 20_000);
    let mut first = env.ctx.clone();
    first.run_id = Arc::from("run-1");
    let old = run_bash(
        &env.inner,
        &first,
        until("go1", "stale-result"),
        Mode::Model { background: true },
    )
    .await;
    assert_eq!(data(&old).job, Some(1), "{old:?}");
    env.go("go1");
    env.jobs_ended(1).await;
    // Told of, never waited on: an untaken result.
    assert_eq!(env.board().take_news(&["run-1".to_string()]).own.len(), 1);

    let mut second = env.ctx.clone();
    second.run_id = Arc::from("run-2");
    let live = run_bash(
        &env.inner,
        &second,
        "sleep 300".to_string(),
        Mode::Model { background: true },
    )
    .await;
    assert_eq!(data(&live).job, Some(2), "{live:?}");
    let ended = env.board().end_run("run-2");
    assert_eq!(ended.len(), 1);

    for response in [env.wait().await, env.stop().await] {
        assert_eq!(response.summary, "no job is running");
        let error = response.error.as_deref().expect("an error");
        assert!(
            error.contains("Job 2 ended when the user stopped the turn")
                && error.contains("no result")
                && error.contains("Do not wait for it"),
            "{error}"
        );
        assert!(!error.contains("result was given"), "{error}");
    }
    ended[0].gone().await;
    env.stop().await;
}

#[tokio::test]
async fn an_ampersand_that_holds_the_pipes_is_a_job_not_a_hang() {
    let env = Env::new(20_000, 5_000, 60_000);
    let began = Instant::now();
    let out = env.bash("sleep 300 & echo $! > bg.pid; echo started").await;
    assert!(
        began.elapsed() < Duration::from_secs(10),
        "a held pipe is no reason to wait for the soft limit"
    );
    assert_eq!(data(&out).job, Some(1), "{out:?}");
    assert!(data(&out).output.contains("started"));
    let pid = env.pid("bg.pid").await;
    env.stop().await;
    assert!(gone(pid).await);
}

#[tokio::test]
async fn a_helper_a_program_starts_for_itself_is_not_adopted() {
    // `sh -c '… &'` is what a build tool does when it starts its daemon: the
    // shell of the call exits and leaves a process in its group, and the line
    // never sent anything to the background itself.
    let env = Env::new(20_000, 5_000, 60_000);
    let began = Instant::now();
    let out = env
        .bash("sh -c 'sleep 300 > /dev/null 2>&1 & echo $! > helper.pid'; echo built")
        .await;
    assert!(
        began.elapsed() < Duration::from_secs(10),
        "it returns at once"
    );
    assert_eq!(out.code, ToolCode::Ok, "{out:?}");
    assert_eq!(data(&out).exit, Some(0));
    assert!(data(&out).output.contains("built"));
    assert_eq!(data(&out).job, None, "no `&` in the line: no job");
    assert!(
        data(&out)
            .notes
            .iter()
            .any(|n| n.contains("nothing tracks")),
        "{:?}",
        data(&out).notes
    );
    assert!(env.board().running().is_none());
    // A helper that holds the pipes is let go the same way, at once.
    let held = env
        .bash("sh -c 'sleep 300 & echo $! > held.pid'; echo built-too")
        .await;
    assert_eq!(data(&held).job, None, "{held:?}");
    assert!(data(&held).output.contains("built-too"));
    assert!(env.board().running().is_none());
    for name in ["helper.pid", "held.pid"] {
        let pid = env.pid(name).await;
        assert!(runs(pid), "what it started is left running");
        let _ = std::process::Command::new("kill")
            .arg(pid.to_string())
            .status();
        assert!(gone(pid).await);
    }
}

#[tokio::test]
async fn a_second_process_left_behind_is_said_to_be_untracked() {
    let env = Env::new(300, 150, 20_000);
    let first = env.bash("echo srv; sleep 300").await;
    assert_eq!(data(&first).job, Some(1), "{first:?}");
    let second = env
        .bash("(sleep 300) > /dev/null 2>&1 & echo $! > bg.pid; echo started")
        .await;
    let result = data(&second);
    assert_eq!(result.job, None);
    assert!(result.output.contains("started"));
    assert!(
        result.notes.iter().any(|n| n.contains("nothing tracks")),
        "{:?}",
        result.notes
    );
    assert_eq!(env.board().running().expect("job 1").id, 1);
    let stray = env.pid("bg.pid").await;
    env.stop().await;
    // Nothing tracks it, so it is still there: clean it up by hand.
    assert!(runs(stray));
    let _ = std::process::Command::new("kill")
        .arg(stray.to_string())
        .status();
    assert!(gone(stray).await);
}

#[tokio::test]
async fn output_through_a_pipe_to_tail_survives_a_job() {
    // The `| tail` case: killed at a timeout, `tail` never printed. As a job,
    // the command runs to its end and `tail` prints.
    let env = Env::new(300, 150, 20_000);
    let started = env
        .bash("(echo head-line; sleep 1; echo tail-line) | tail -n 1")
        .await;
    assert_eq!(data(&started).job, Some(1), "{started:?}");
    let ended = wait_to_the_end(&env).await;
    assert_eq!(data(&ended).exit, Some(0));
    assert!(
        data(&ended).output.contains("tail-line"),
        "{:?}",
        data(&ended).output
    );
}

#[tokio::test]
async fn wait_and_stop_with_no_job_say_so() {
    let env = Env::new(300, 150, 20_000);
    for response in [env.wait().await, env.stop().await] {
        assert_eq!(response.code, ToolCode::Error);
        assert_eq!(response.summary, "no job is running");
        assert!(response
            .error
            .as_deref()
            .unwrap()
            .contains("`background` true"));
    }
}

#[tokio::test]
async fn a_job_that_ended_before_wait_gives_its_result_once() {
    let env = Env::new(300, 150, 20_000);
    let started = env.bash(&until("go", "late")).await;
    assert_eq!(data(&started).job, Some(1), "{started:?}");
    env.go("go");
    // It ended with no `wait` in flight: the board has it as news.
    env.jobs_ended(1).await;
    let result = env.wait().await;
    assert!(data(&result).output.contains("late"), "{result:?}");
    assert_eq!(data(&result).exit, Some(0));
    assert_eq!(env.wait().await.summary, "no job is running");
}

#[tokio::test]
async fn wait_gives_the_result_of_the_job_it_waited_on_not_an_older_one() {
    let env = Env::new(1_000, 150, 20_000);
    let first = env.bash(&until("go1", "first-result")).await;
    assert_eq!(data(&first).job, Some(1), "{first:?}");
    // The first ends while nobody waits, and the next request tells so.
    env.go("go1");
    env.jobs_ended(1).await;
    let news = env.board().take_news(&[String::new()]).own;
    assert_eq!(news.len(), 1);
    assert_eq!(news[0].id, 1);
    // A second job, and a `wait` on it.
    let second = env.bash(&until("go2", "second-result")).await;
    assert_eq!(data(&second).job, Some(2), "{second:?}");
    let trigger = env.path("go2");
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        std::fs::write(trigger, "").unwrap();
    });
    let waited = env.wait().await;
    assert!(
        waited.summary.starts_with("job 2 ended"),
        "the job waited on: {}",
        waited.summary
    );
    assert!(data(&waited).output.contains("second-result"), "{waited:?}");
    assert!(!data(&waited).output.contains("first-result"));
    // The first job's result was not taken by that wait.
    let again = env.wait().await;
    assert!(
        again.summary.starts_with("job 1 ended"),
        "{}",
        again.summary
    );
    assert!(data(&again).output.contains("first-result"), "{again:?}");
    assert_eq!(env.wait().await.summary, "no job is running");
}

#[tokio::test]
async fn wait_with_no_job_running_gives_the_last_started_not_an_older_one() {
    let env = Env::new(300, 150, 20_000);
    let first = env.bash(&until("go1", "first-result")).await;
    assert_eq!(data(&first).job, Some(1), "{first:?}");
    env.go("go1");
    env.jobs_ended(1).await;
    // The first ended unwaited, and the next request told so.
    assert_eq!(env.board().take_news(&[String::new()]).own.len(), 1);
    let second = env.bash(&until("go2", "second-result")).await;
    assert_eq!(data(&second).job, Some(2), "{second:?}");
    env.go("go2");
    env.jobs_ended(2).await;
    let waited = env.wait().await;
    assert!(
        waited.summary.starts_with("job 2 ended"),
        "the last job it started: {}",
        waited.summary
    );
    assert!(data(&waited).output.contains("second-result"), "{waited:?}");
    let older = env.wait().await;
    assert!(
        older.summary.starts_with("job 1 ended"),
        "{}",
        older.summary
    );
    assert_eq!(env.wait().await.summary, "no job is running");
}

#[tokio::test]
async fn an_ampersand_that_holds_the_pipes_while_a_job_runs_is_let_go_at_once() {
    let env = Env::new(20_000, 300, 60_000);
    let first = env.background("echo srv; sleep 300").await;
    assert_eq!(data(&first).job, Some(1), "{first:?}");
    let began = Instant::now();
    let out = env.bash("sleep 300 & echo $! > bg.pid; echo started").await;
    assert!(
        began.elapsed() < Duration::from_secs(10),
        "no job can be it, so nothing is waited for: {:?}",
        began.elapsed()
    );
    assert_eq!(out.code, ToolCode::Ok, "{out:?}");
    assert_eq!(data(&out).exit, Some(0));
    assert_eq!(data(&out).job, None, "job 1 still holds the slot");
    assert!(data(&out).output.contains("started"));
    let notes = data(&out).notes.join("\n");
    assert!(
        notes.contains("nothing tracks") && notes.contains("job 1 runs"),
        "{notes}"
    );
    assert_eq!(env.board().running().expect("job 1").id, 1);
    let stray = env.pid("bg.pid").await;
    env.stop().await;
    assert!(runs(stray), "nothing tracks it, so it was not killed");
    let _ = std::process::Command::new("kill")
        .arg(stray.to_string())
        .status();
    assert!(gone(stray).await);
}

#[tokio::test]
async fn the_user_shell_says_it_has_no_jobs_for_what_it_left_running() {
    let env = Env::new(20_000, 20_000, 60_000);
    let out = run_bash(
        &env.inner,
        &env.ctx,
        "(sleep 300) > /dev/null 2>&1 & echo $! > bg.pid; echo started".to_string(),
        Mode::Shell { timeout_secs: 30 },
    )
    .await;
    assert_eq!(data(&out).job, None, "{out:?}");
    let notes = data(&out).notes.join("\n");
    assert!(
        notes.contains("nothing tracks")
            && notes.contains("no jobs")
            && !notes.contains("one job runs at a time"),
        "{notes}"
    );
    let stray = env.pid("bg.pid").await;
    let _ = std::process::Command::new("kill")
        .arg(stray.to_string())
        .status();
    assert!(gone(stray).await);
}

#[tokio::test]
async fn the_user_shell_keeps_its_synchronous_kill_with_partial_output() {
    let env = Env::new(20_000, 20_000, 60_000);
    let began = Instant::now();
    let out = run_bash(
        &env.inner,
        &env.ctx,
        "echo before; sleep 30".to_string(),
        Mode::Shell { timeout_secs: 1 },
    )
    .await;
    assert!(began.elapsed() < Duration::from_secs(10));
    assert_eq!(out.code, ToolCode::Error, "{out:?}");
    assert!(data(&out).output.contains("before"));
    assert_eq!(data(&out).job, None);
    assert!(env.board().running().is_none());
}

/// The result of a job that was a failed search says what the job's own
/// output holds, and nothing it does not: its stderr when it kept it, else
/// that the error output is not there. The job's end runs nothing again.
#[tokio::test]
async fn a_job_whose_search_failed_gets_the_static_explanation_only() {
    let env = Env::new(300, 150, 20_000);
    // The search fails when the job is let go, with its stderr thrown away.
    let started = env
        .bash(&format!(
            "while [ ! -e {} ]; do sleep 0.05; done; grep -E 'eval(' -rn . 2>/dev/null | head",
            env.path("go").display()
        ))
        .await;
    assert_eq!(data(&started).job, Some(1), "{started:?}");
    env.go("go");
    env.jobs_ended(1).await;
    let result = env.wait().await;
    // The pipeline of the job's last line is the search: its words are not in
    // the result, and the result does not cite what it does not hold.
    assert_eq!(result.code, ToolCode::Error, "{result:?}");
    let error = result.error.as_deref().unwrap_or_default();
    assert!(error.contains("error output was discarded"), "{error}");
    assert!(
        !error.contains("stderr says") && !error.contains("that stage said"),
        "{error}"
    );
}
