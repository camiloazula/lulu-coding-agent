//! Job tests of test runs that become jobs, and of what ends or changes with a job.

use super::*;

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
