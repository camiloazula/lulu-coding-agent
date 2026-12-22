//! A command that carries on as a job: wait, stop, the kills, and a second command.

use super::*;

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
            .is_some_and(|command| command.contains("echo first")),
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
    ctx.session.state = env.ctx.session.state.clone();
    ctx.call.progress = Some(progress);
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
    ctx.session.state = env.ctx.session.state.clone();
    ctx.call.progress = Some(progress);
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
    let (mut witness, script) =
        witnessed("(sleep 300 & echo >&3; wait) & echo listening; wait").await;
    let started = env.bash(&script).await;
    assert_eq!(data(&started).job, Some(1), "{started:?}");
    witness.said().await.expect("the grandchild is started");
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
            .is_some_and(|command| command.contains("listening")),
        "{stopped:?}"
    );
    assert_eq!(data(&stopped).exit, None, "a stopped job has no exit code");
    assert!(
        data(&stopped).notes.iter().any(|n| n.contains("setsid")),
        "what `stop` cannot reach is said: {:?}",
        data(&stopped).notes
    );
    witness
        .gone()
        .await
        .expect("the grandchild is gone with `stop`");
    assert!(env.board().running().is_none());
    // Nothing is left to stop or to wait for.
    assert_eq!(env.stop().await.summary, "no job is running");
}

#[tokio::test]
async fn a_cancelled_call_kills_the_whole_process_group() {
    let env = Env::new(20_000, 20_000, 60_000);
    let (mut witness, script) = witnessed("sleep 300 & echo >&3; wait").await;
    // The call is dropped while its command runs, as a cancel does.
    tokio::select! {
        out = env.bash(&script) => panic!("the call ended: {out:?}"),
        said = witness.said() => said.expect("the command runs"),
    }
    witness
        .gone()
        .await
        .expect("nothing outlives the cancelled call");
    assert!(env.board().running().is_none());
}

#[tokio::test]
async fn a_session_that_ends_kills_its_job() {
    let env = Env::new(300, 150, 20_000);
    let (mut witness, script) = witnessed("sleep 300 & echo >&3; wait").await;
    let started = env.bash(&script).await;
    assert_eq!(data(&started).job, Some(1), "{started:?}");
    witness.said().await.expect("the child is started");
    // The session's state is dropped (a session boundary): the job goes with it.
    let Env { ctx, inner, dir } = env;
    drop(ctx);
    witness.gone().await.expect("the job ends with its session");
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
    first.run.id = Arc::from("run-1");
    let started = run_bash(
        &env.inner,
        &first,
        "sleep 30; echo one".to_string(),
        BashCaller::Model { background: false },
    )
    .await;
    assert_eq!(data(&started).job, Some(1), "{started:?}");
    assert!(env.board().running().expect("a job").interested.is_empty());

    let mut again = env.ctx.clone();
    again.run.id = Arc::from("run-2");
    let repeat = run_bash(
        &env.inner,
        &again,
        "sleep 30; echo one".to_string(),
        BashCaller::Model { background: false },
    )
    .await;
    assert!(data(&repeat).again, "{repeat:?}");
    let mut waits = env.ctx.clone();
    waits.run.id = Arc::from("run-3");
    let waited = run_wait(&env.inner, &waits).await;
    assert_eq!(data(&waited).job, Some(1), "still running: {waited:?}");

    let job = env.board().running().expect("the job runs");
    assert_eq!(job.run_id, "run-1", "it stays the first run's");
    assert_eq!(job.interested, ["run-2", "run-3"]);
    assert_eq!(env.board().end_run("run-2").len(), 0);
    assert_eq!(env.board().end_run("run-1").len(), 1);
}
