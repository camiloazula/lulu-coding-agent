//! Job tests of a job an earlier run started, as a later run sees it.

use super::*;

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
    let board = JobBoard::existing(&ctx.session.state).expect("a board");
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
    let ended = JobBoard::existing(&ctx.session.state)
        .and_then(|board| board.last_finished())
        .expect("the job ended");
    let logged = tools::job_news::ended_log(std::slice::from_ref(&ended));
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
    JobBoard::of(&ctx.session.state).set_one_shot();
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
    let board = JobBoard::existing(&ctx.session.state).expect("a board");
    assert!(board.running().is_none());
}
