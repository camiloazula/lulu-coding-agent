//! The job model end to end through the tools' own runs: a command that
//! outlives its foreground budget, `background`, `wait`, `stop`, and what a
//! cancel, a session's end and a shell's `&` do to what they started.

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
    let env = Env::new(300, 150, 20_000);
    let started = env.bash("echo first; sleep 1; echo last; exit 4").await;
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

    let ended = wait_to_the_end(&env).await;
    assert_eq!(
        ended.code,
        ToolCode::Error,
        "a non-zero exit is an error: {ended:?}"
    );
    let last = data(&ended);
    assert_eq!(last.exit, Some(4));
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
    let env = Env::new(300, 150, 20_000);
    let started = env.bash("echo one; sleep 1; echo two; sleep 30").await;
    assert!(data(&started).output.contains("one"));
    let mut seen = String::new();
    for _ in 0..30 {
        let waited = env.wait().await;
        assert_eq!(waited.code, ToolCode::Ok, "{waited:?}");
        assert_eq!(data(&waited).job, Some(1), "still running");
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
    let started = env.bash("cd sub; echo moved; sleep 1; echo done").await;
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
    let ended = wait_to_the_end(&env).await;
    assert_eq!(data(&ended).exit, Some(0), "{ended:?}");
    let after = env.bash("basename \"$(pwd)\"").await;
    assert_eq!(data(&after).output.trim(), root, "{after:?}");
}

#[tokio::test]
async fn a_second_command_past_its_budget_stays_in_the_foreground_and_names_the_job() {
    // The hard limit is short here: the second command is killed at it.
    let env = Env::new(300, 150, 1_500);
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
    // A background one that does not end is killed at the hard limit, with
    // what it wrote, and the error names the job.
    let third = env.background("echo partial; sleep 30").await;
    assert_eq!(third.code, ToolCode::Error, "{third:?}");
    assert_eq!(third.summary, "killed at the 1s limit");
    assert!(data(&third).output.contains("partial"));
    let error = third.error.as_deref().unwrap();
    assert!(
        error.contains("Job 1") && error.contains("`stop`"),
        "{error}"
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
    let started = env.bash("sleep 1; echo late").await;
    assert_eq!(data(&started).job, Some(1), "{started:?}");
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    // It ended with no `wait` in flight: the board has it as news.
    assert_eq!(env.board().ended(), 1);
    let result = env.wait().await;
    assert!(data(&result).output.contains("late"), "{result:?}");
    assert_eq!(data(&result).exit, Some(0));
    assert_eq!(env.wait().await.summary, "no job is running");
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
