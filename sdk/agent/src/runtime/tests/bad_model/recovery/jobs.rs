//! Recovery tests of the background jobs a stopped, failed or resumed run leaves.

use super::*;

/// Stopping a turn that started a background job ends the job, with its
/// group, and the journal's cancelled line names it.
#[tokio::test]
async fn a_cancelled_turn_ends_the_job_it_started_and_the_journal_names_it() {
    use capabilities_core::jobs::JobBoard;
    use capabilities_core::process::group_alive;
    let job = "echo $$ > group; sleep 300 & sleep 300";
    let model = ScriptedModel::new(vec![
        call_turn(
            "b1",
            "bash",
            &serde_json::json!({ "command": job, "background": true }).to_string(),
        ),
        text_turn("never streamed"),
    ])
    .hanging(&[1]);
    let session = Session::in_mode(model, "20261210-cancelled-job", Some("bypass"));

    // The background grace is 2 s: the stop is made on the second request.
    session
        .cancelled_turn_after(QUESTION, std::time::Duration::from_secs(5))
        .await;

    let group: i32 = std::fs::read_to_string(session.dir.path().join("group"))
        .expect("the job wrote its group")
        .trim()
        .parse()
        .expect("a group id");
    let board = JobBoard::existing(&session.bundle.session_states().get(&session.id))
        .expect("the job had a board");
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

    let cancelled = session
        .journal()
        .into_iter()
        .find(|event| event.kind == history::HistoryKind::TurnCancelled)
        .expect("the stop is journaled");
    assert_eq!(cancelled.command.as_deref(), Some(job), "{cancelled:?}");
    assert_eq!(cancelled.status.as_deref(), Some("job_stopped"));

    // The saved marker says so too, so the model does not wait for it.
    let transcript = session.transcript().await;
    assert!(
        transcript[1].contains("It had started a background job, `echo $$ > group;"),
        "{}",
        transcript[1]
    );
}

/// The note names the job a stop ended only when the stop that ended the turn
/// is the one that ended it: r1 is stopped (its job is killed), r2 starts the
/// same command again and fails (the job runs on), and r3's note does not say
/// the stop killed a job, though the journal still holds r1's stop. What the
/// digest lists says which call's job died.
#[tokio::test]
async fn a_later_run_that_started_the_job_again_is_not_told_the_old_stop_killed_it() {
    use capabilities_core::jobs::JobBoard;
    let job = "sleep 300";
    let model = ScriptedModel::new(vec![
        call_turn(
            "b1",
            "bash",
            &serde_json::json!({ "command": job, "background": true }).to_string(),
        ),
        text_turn("never streamed"),
        call_turn(
            "b2",
            "bash",
            &serde_json::json!({ "command": job, "background": true }).to_string(),
        ),
        text_turn("never streamed either"),
        // The answer is held once for the job that runs, and given again.
        text_turn("The job still runs."),
        text_turn("The job still runs."),
    ])
    .hanging(&[1])
    .failing(&[3]);
    let session = Session::in_mode(model, "20261210-stop-then-restart", Some("bypass"));

    session
        .cancelled_turn_after(QUESTION, std::time::Duration::from_secs(5))
        .await;
    assert!(
        session.turn("go on", false).await.is_none(),
        "the second run failed"
    );
    let board = JobBoard::existing(&session.bundle.session_states().get(&session.id))
        .expect("the job had a board");
    assert_eq!(
        board.running().map(|running| running.command),
        Some(job.to_string()),
        "the failed run's job runs on"
    );

    let resumed = session.turn("go on", false).await.expect("it settles");
    assert_eq!(resumed.output(), "The job still runs.");
    let requests = session.requests();
    let note = last_message(&requests[4]);
    assert!(note.starts_with(RESUME_OPEN), "{note}");
    assert!(
        !note.contains("the stop killed it"),
        "the stop of r1 is not what ended r2: {note}"
    );
    assert!(
        note.contains("-> stopped with the turn"),
        "r1's call is the one that died: {note}"
    );
    assert!(
        note.contains("-> running"),
        "r2's call started a job that runs on: {note}"
    );
    board.kill_now();
}

/// A failed turn leaves its job running for the next message to resume, and
/// the resumed run has an id of its own; the two are one user turn, so
/// stopping the resumed run ends the job the failed run started, with its
/// group, and the journal and the saved marker name it.
#[tokio::test]
async fn stopping_the_resumed_run_ends_the_job_a_failed_run_left() {
    use capabilities_core::jobs::JobBoard;
    use capabilities_core::process::group_alive;
    let job = "echo $$ > group; sleep 300 & sleep 300";
    let model = ScriptedModel::new(vec![
        call_turn(
            "b1",
            "bash",
            &serde_json::json!({ "command": job, "background": true }).to_string(),
        ),
        text_turn("never streamed"),
        text_turn("never streamed either"),
    ])
    .failing(&[1])
    .hanging(&[2]);
    let session = Session::in_mode(model, "20261210-resumed-stop-job", Some("bypass"));

    let failed = session.request(QUESTION, false);
    let failed_run = failed.run_id.clone();
    assert!(session.run(failed).await.is_none(), "the first run failed");
    let group: i32 = std::fs::read_to_string(session.dir.path().join("group"))
        .expect("the job wrote its group")
        .trim()
        .parse()
        .expect("a group id");
    let board = JobBoard::existing(&session.bundle.session_states().get(&session.id))
        .expect("the job had a board");
    let kept = board.running().expect("a failed turn keeps its job");
    assert_eq!(kept.run_id, failed_run);
    assert!(group_alive(group), "the job runs on");

    // The next message resumes the turn under a new run id, and is stopped.
    let resumed = session.request("go on", false);
    let resumed_run = resumed.run_id.clone();
    assert_ne!(resumed_run, failed_run);
    let cleanup = resumed.cleanup_tracker.clone();
    let run = session.bundle.run_turn(resumed, None);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(500), run)
            .await
            .is_err(),
        "the hanging resumed run is stopped"
    );
    // The run's own teardown did it: nothing else has been called yet.
    cleanup.wait().await;
    assert!(board.running().is_none(), "the job ended with the turn");
    for _ in 0..200 {
        if !group_alive(group) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(!group_alive(group), "its whole group is gone");
    let news = board.take_news(&[resumed_run.clone(), failed_run.clone()]);
    assert!(
        news.own.is_empty() && news.other.is_empty(),
        "its end is no news"
    );

    let cancelled = session
        .journal()
        .into_iter()
        .find(|event| {
            event.kind == history::HistoryKind::TurnCancelled && event.run_id == resumed_run
        })
        .expect("the stop is journaled under the resumed run");
    assert_eq!(cancelled.command.as_deref(), Some(job), "{cancelled:?}");
    assert_eq!(cancelled.status.as_deref(), Some("job_stopped"));

    // The session layer's own call finds nothing more to end, and the marker
    // it records says what the stop ended.
    assert!(session
        .bundle
        .end_run_jobs(&session.id, &resumed_run)
        .await
        .is_empty());
    let record = session
        .bundle
        .record_cancelled_turn(&session.id, &resumed_run, "go on", Vec::new(), None)
        .await
        .expect("the conversation reads");
    session.save(record).await;
    let transcript = session.transcript().await;
    assert!(
        transcript
            .iter()
            .any(|message| message.contains("It had started a background job, `echo $$ > group;")),
        "{transcript:?}"
    );
}

/// The session layer's late call ends the failed run's job too, when the
/// stop landed after the run loop returned: the same set of runs.
#[tokio::test]
async fn the_late_stop_of_a_resumed_run_ends_the_failed_runs_job_too() {
    use capabilities_core::jobs::JobBoard;
    use capabilities_core::process::group_alive;
    let job = "echo $$ > group; sleep 300 & sleep 300";
    let model = ScriptedModel::new(vec![
        call_turn(
            "b1",
            "bash",
            &serde_json::json!({ "command": job, "background": true }).to_string(),
        ),
        text_turn("never streamed"),
    ])
    .failing(&[1]);
    let session = Session::in_mode(model, "20261210-late-stop-job", Some("bypass"));
    let failed = session.request(QUESTION, false);
    let failed_run = failed.run_id.clone();
    assert!(session.run(failed).await.is_none(), "the first run failed");
    let group: i32 = std::fs::read_to_string(session.dir.path().join("group"))
        .expect("the job wrote its group")
        .trim()
        .parse()
        .expect("a group id");
    let board = JobBoard::existing(&session.bundle.session_states().get(&session.id))
        .expect("the job had a board");
    // A run that resumes the turn, as the run's start records it.
    board.join_turn("resumed-run", std::slice::from_ref(&failed_run));

    // A run of another turn ends nothing.
    assert!(session
        .bundle
        .end_run_jobs(&session.id, "another-run")
        .await
        .is_empty());
    assert!(group_alive(group));
    let ended = session
        .bundle
        .end_run_jobs(&session.id, "resumed-run")
        .await;
    assert_eq!(ended, [job]);
    assert!(!group_alive(group), "its whole group is gone");
    assert!(board.running().is_none());
}

/// A job that runs until the file `go` exists, writing `line` as it ends. Its
/// shell's pid is in `job.pid` first, for [`let_go`].
fn until_go(line: &str) -> String {
    format!("echo $$ > job.pid; while [ ! -f go ]; do sleep 0.1; done; echo {line}")
}

/// The foreground command that ends a job waiting for `go`: it makes the file,
/// and returns once the process in `job.pid` has ended and been reaped, so the
/// job is over when the call's result is.
fn let_go() -> String {
    serde_json::json!({
        "command": r#"touch go; while kill -0 "$(cat job.pid)" 2>/dev/null; do sleep 0.05; done"#
    })
    .to_string()
}

fn background_call(id: &str, command: &str) -> Vec<StreamEvent> {
    call_turn(
        id,
        "bash",
        &serde_json::json!({ "command": command, "background": true }).to_string(),
    )
}

/// Whether the model was sent a `job_ended` note in `request`, and what it
/// says.
fn job_ended_notes(request: &CompletionRequest) -> Vec<String> {
    request
        .messages
        .iter()
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::Text { content } if content.contains("kind=\"job_ended\"") => {
                Some(content.to_string())
            }
            _ => None,
        })
        .collect()
}

/// A turn that fails keeps its job for the next message, and the run that
/// resumes the turn has a new id of its own yet hears how the job ended: the
/// job is its turn's.
#[tokio::test]
async fn a_failed_turns_job_survives_and_the_resuming_run_hears_of_its_end() {
    use capabilities_core::jobs::JobBoard;
    let model = ScriptedModel::new(vec![
        background_call("b1", &until_go("built-ok")),
        text_turn("never streamed"),
        text_turn("The build is running."),
        text_turn("The build finished."),
    ])
    .failing(&[1]);
    let session = Session::in_mode(model, "20261210-failed-job", Some("bypass"));

    assert!(session.turn(QUESTION, false).await.is_none(), "it failed");

    let board = JobBoard::existing(&session.bundle.session_states().get(&session.id))
        .expect("the job had a board");
    let job = board.running().expect("a failed turn keeps its job");
    assert_eq!(job.id, 1);
    // It ends while nobody is running a turn.
    std::fs::write(session.dir.path().join("go"), "").expect("the job's file");
    for _ in 0..200 {
        if board.ended() == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(board.ended(), 1, "the job ended");

    let resumed = session.turn("go on", false).await.expect("it settles");
    assert_eq!(resumed.output(), "The build finished.");
    let requests = session.requests();
    let notes = job_ended_notes(requests.last().expect("a request"));
    assert_eq!(notes.len(), 1, "told once: {notes:?}");
    assert!(notes[0].contains("built-ok"), "{}", notes[0]);
    // A later turn is not told again.
    session.turn("and now?", false).await.expect("it settles");
    let again = job_ended_notes(session.requests().last().expect("a request"));
    assert!(again.is_empty(), "said once: {again:?}");
}

/// A later run that `wait`s on an earlier run's job and times out is told when
/// the job ends, as the run that started it would be.
#[tokio::test]
async fn a_later_run_that_waited_on_an_earlier_runs_job_is_told_when_it_ends() {
    let model = ScriptedModel::new(vec![
        // Turn one starts the job, and its answer is held for it once.
        background_call("b1", &until_go("built-ok")),
        text_turn("The build is running."),
        text_turn("It runs; I will check on it later."),
        // Turn two waits (the budget is 2 s: it times out), ends the job, and
        // answers.
        call_turn("w1", "wait", "{}"),
        call_turn("g1", "bash", &let_go()),
        // The job's end reaches the run with the results of that call, and
        // the answer follows it.
        text_turn("The build is done."),
    ]);
    let session = Session::with_foreground(model, "20261210-waited-job", "bypass", 2);

    session.turn(QUESTION, false).await.expect("it settles");
    let requests = session.requests();
    assert!(
        job_ended_notes(requests.last().expect("a request")).is_empty(),
        "the job still runs"
    );

    let second = session.turn("how is the build?", false).await;
    assert_eq!(second.expect("it settles").output(), "The build is done.");
    let requests = session.requests();
    let waited = requests
        .iter()
        .flat_map(|request| &request.messages)
        .flat_map(|message| &message.parts)
        .any(|part| {
            matches!(part, Part::ToolResult { call_id, content }
                if call_id == "w1" && content.contains("still running"))
        });
    assert!(waited, "the wait timed out");
    let notes = job_ended_notes(requests.last().expect("a request"));
    assert_eq!(notes.len(), 1, "told once: {notes:?}");
    assert!(notes[0].contains("built-ok"), "{}", notes[0]);
}
