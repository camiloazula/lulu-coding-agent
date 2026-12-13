//! Job tests of waiting: a job waited on, a log poll sent to `wait`, an answer held once.

use super::*;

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
        // Not `let_go`: a job the model waited on that ends inside the call
        // that let it go is told as news today (7b), and the last claim
        // catches it. After `touch go` the job's 0.1 s loop has yet to see
        // the file, so `wait` takes its end first, but not on every run of
        // a loaded machine.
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
    // Its end is no news, for the model waited on it. A red run here is 7b's
    // "take_news skips jobs the model waited on": it says the news it was
    // told, beside the result the second `wait` gave as well.
    let news: Vec<&str> = seen
        .nudges
        .iter()
        .filter(|(kind, _)| *kind == NudgeKind::JobEnded)
        .map(|(_, text)| text.as_str())
        .collect();
    assert_eq!(
        seen.nudged(NudgeKind::JobEnded),
        0,
        "a job the model waited on was told as news: {news:?}; and w2 gave: {ended}"
    );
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
    assert!(JobBoard::existing(&ctx.session.state)
        .expect("a board")
        .running()
        .is_none());
}

/// A `wait` in the reply whose `bash` call ended the job it waited on is no
/// repeat of the `wait` before it: the job's end changed the world, and its
/// result is what it gives.
#[tokio::test]
async fn a_wait_beside_the_call_that_ended_its_job_gives_the_result() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let mut ends = call_turn("g1", "bash", &let_go());
    ends.pop();
    ends.extend(call_turn("w2", "wait", "{}"));
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &background(&until_go("built-ok"))),
        call_turn("w1", "wait", "{}"),
        ends,
        text_turn("The build finished."),
    ]);

    let seen = play(jobs_runner(model, &dir, 1), ctx.clone()).await;

    assert!(
        seen.result("w1").contains("still running"),
        "{}",
        seen.result("w1")
    );
    assert_eq!(seen.held("w2"), None, "{}", seen.result("w2"));
    let ended = seen.result("w2");
    assert!(ended.contains("job 1 ended"), "{ended}");
    assert!(ended.contains("built-ok"), "{ended}");
    end_job(&ctx);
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
        call_turn("g1", "bash", &let_go()),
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
        call_turn("g1", "bash", &let_go()),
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
    let board = JobBoard::existing(&ctx.session.state).expect("a board");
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
        call_turn("g1", "bash", &let_go()),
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
