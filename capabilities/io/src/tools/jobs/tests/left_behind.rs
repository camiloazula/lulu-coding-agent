//! What a shell leaves behind, ampersands, the result wait gives, and the user's shell.

use super::*;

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
    first.run.id = Arc::from("run-1");
    let old = run_bash(
        &env.inner,
        &first,
        until("go1", "stale-result"),
        BashCaller::Model { background: true },
    )
    .await;
    assert_eq!(data(&old).job, Some(1), "{old:?}");
    env.go("go1");
    env.jobs_ended(1).await;
    // Told of, never waited on: an untaken result.
    assert_eq!(env.board().take_news(&["run-1".to_string()]).own.len(), 1);

    let mut second = env.ctx.clone();
    second.run.id = Arc::from("run-2");
    let live = run_bash(
        &env.inner,
        &second,
        "sleep 300".to_string(),
        BashCaller::Model { background: true },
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
        BashCaller::Shell { timeout_secs: 30 },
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
        BashCaller::Shell { timeout_secs: 1 },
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
