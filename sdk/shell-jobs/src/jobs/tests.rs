//! The jobs' tests: runs, their groups and handles, the board, results and news.

use super::*;
use crate::process::{group_alive, own_process_group, process_group_id};

mod sinks;

/// `script` run by `sh`, as a run.
fn start(script: &str) -> ShellProcess {
    let mut command = tokio::process::Command::new("sh");
    command
        .arg("-c")
        .arg(script)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    own_process_group(&mut command);
    let child = command.spawn().expect("sh starts");
    let group = process_group_id(&child);
    ShellProcess::spawn(child, group, None)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn capture(chunks: &[&[u8]]) -> Capture {
    let mut capture = Capture::default();
    for chunk in chunks {
        capture.push(chunk);
    }
    capture
}

#[test]
fn a_short_stream_is_kept_whole_and_read_from_a_mark() {
    let capture = capture(&[b"one\n", b"two\n"]);
    let (all, end) = capture.since(0);
    assert_eq!(all, b"one\ntwo\n");
    assert_eq!(end, 8);
    let (rest, _) = capture.since(4);
    assert_eq!(rest, b"two\n");
    assert!(capture.since(8).0.is_empty());
}

#[test]
fn a_long_stream_keeps_its_start_and_its_end() {
    let mut capture = Capture::default();
    let line = vec![b'x'; 1000];
    for _ in 0..(MAX_STREAM_BYTES / 1000) {
        capture.push(&line);
    }
    capture.push(b"THE END");
    let (all, end) = capture.since(0);
    assert_eq!(end, capture.total);
    assert!(all.len() < MAX_STREAM_BYTES);
    assert!(all.ends_with(b"THE END"));
    assert!(
        String::from_utf8_lossy(&all).contains("bytes omitted"),
        "the dropped middle is said"
    );
    // A reader past the dropped middle gets the end alone.
    let (late, _) = capture.since(end - 7);
    assert_eq!(late, b"THE END");
}

#[tokio::test]
async fn a_run_is_over_with_its_code_and_what_it_wrote() {
    let run = start("echo out; echo err >&2; exit 3");
    let phase = run.finished(Duration::from_secs(20)).await;
    assert_eq!(
        phase,
        Phase::Done {
            code: Some(3),
            killed: false
        }
    );
    let output = run.output();
    assert_eq!(text(&output.stdout), "out\n");
    assert_eq!(text(&output.stderr), "err\n");
    // Read again from a mark, nothing is new.
    let mut cursor = Cursor::default();
    assert_eq!(text(&run.output_since(&mut cursor).stdout), "out\n");
    assert!(run.output_since(&mut cursor).stdout.is_empty());
}

#[tokio::test]
async fn a_shell_that_leaves_a_process_with_closed_pipes_is_left_not_done() {
    let run = start("sleep 30 > /dev/null 2>&1 & echo started");
    let phase = run.settled(Duration::from_secs(20)).await;
    assert!(
        matches!(
            phase,
            Phase::Left {
                code: Some(0),
                pipes_open: false
            }
        ),
        "{phase:?}"
    );
    assert_eq!(text(&run.output().stdout), "started\n");
    let over = run.kill().await;
    assert!(matches!(over, Phase::Done { killed: true, .. }), "{over:?}");
}

/// A killed run kills again while its group lives: a process that joined the
/// group after the kill, as a child forked across it can on macOS, dies at the
/// next look, and the run ends. Unix only: a process joins a group by
/// `setpgid`, and its signal is read from its status.
#[cfg(unix)]
#[tokio::test]
async fn a_killed_run_kills_again_what_joined_its_group_after_the_kill() {
    let board = JobBoard::default();
    let run = start("sleep 300");
    let group = run.0.shared.group.expect("a group of its own");
    board
        .register(&run, "sleep 300", JobOrigin::Explicit, "run-1")
        .expect("a job");
    board.kill_now();
    // No await since the kill: the killed shell is not reaped, so its group
    // is still there to join.
    let mut late = tokio::process::Command::new("sleep")
        .arg("300")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(group)
        .kill_on_drop(true)
        .spawn()
        .expect("a process joins the killed run's group");
    let reaped = tokio::spawn(async move { late.wait().await });

    let over = run.finished(Duration::from_secs(30)).await;
    if !matches!(over, Phase::Done { .. }) {
        // The run is not over, so the group is still its own to kill; a run
        // that is over is not killed, for its group id may be another
        // process's by now.
        kill_process_group(group);
    }
    assert!(matches!(over, Phase::Done { killed: true, .. }), "{over:?}");
    // Nothing but the run killed the member: the first kill came before it
    // joined, and the test has killed nothing.
    let status = tokio::time::timeout(Duration::from_secs(30), reaped)
        .await
        .expect("the late member is over")
        .expect("the reaper")
        .expect("its status");
    assert_eq!(
        std::os::unix::process::ExitStatusExt::signal(&status),
        Some(9),
        "the run's kill again ended the late member: {status:?}"
    );
}

#[tokio::test]
async fn a_background_process_holding_the_pipes_is_left_with_them_open() {
    let run = start("sleep 30 & echo started");
    let phase = run.settled(Duration::from_secs(20)).await;
    assert!(
        matches!(
            phase,
            Phase::Left {
                pipes_open: true,
                ..
            }
        ),
        "{phase:?}"
    );
    run.kill().await;
    assert!(run.is_done());
}

#[tokio::test]
async fn the_last_handle_dropped_kills_the_group_and_release_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let pidfile = dir.path().join("pid");
    let run = start(&format!("sleep 30 & echo $! > {}; wait", pidfile.display()));
    let pid = loop {
        if let Ok(text) = std::fs::read_to_string(&pidfile) {
            if let Ok(pid) = text.trim().parse::<i32>() {
                break pid;
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let group = run.0.shared.group.expect("a group");
    let clone = run.clone();
    drop(run);
    assert!(group_alive(group), "a handle is left: nothing is killed");
    drop(clone);
    for _ in 0..200 {
        if !group_alive(group) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the grandchild {pid} outlived the last handle");
}

#[tokio::test]
async fn a_released_run_outlives_its_handle() {
    let run = start("sleep 30 > /dev/null 2>&1 &");
    let group = run.0.shared.group.expect("a group");
    run.settled(Duration::from_secs(20)).await;
    run.release();
    drop(run);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(group_alive(group), "released: left running");
    kill_process_group(group);
}

#[tokio::test]
async fn the_board_keeps_one_job_and_counts_the_ones_that_end() {
    let board = JobBoard::default();
    let first = start("sleep 30");
    let info = board
        .register(&first, "sleep 30", JobOrigin::SoftLimit, "run-1")
        .expect("the first job");
    assert_eq!(info.id, 1);
    assert_eq!(
        info.run_id, "run-1",
        "the job knows the run that started it"
    );
    let second = start("echo never-a-job");
    let busy = board
        .register(&second, "echo", JobOrigin::Explicit, "run-1")
        .expect_err("one job at a time");
    assert_eq!(busy.id, 1);
    assert_eq!(board.ended(), 0, "a job's start is no change");
    assert!(board.unattended(), "a job nobody waited on");
    board.note_waited("run-1");
    assert!(!board.unattended());
    let stopped = board.stop().await.expect("stopped");
    assert!(stopped.stopped && stopped.id == 1);
    assert_eq!(stopped.run_id, "run-1", "and so does its end");
    assert_eq!(board.ended(), 1, "a job's end is a change");
    assert!(board.running().is_none());
    // A new job gets a new number.
    let third = start("true");
    assert_eq!(
        board
            .register(&third, "true", JobOrigin::Explicit, "run-1")
            .expect("a free slot")
            .id,
        2
    );
    third.finished(Duration::from_secs(20)).await;
    let news = board.take_news(&["run-1".to_string()]).own;
    assert_eq!(news.len(), 1);
    assert_eq!(news[0].code, Some(0));
    assert!(
        board.take_news(&["run-1".to_string()]).own.is_empty(),
        "said once"
    );
    assert!(board.take_result().is_some(), "`wait` still has the result");
    assert!(board.take_result().is_none());
    assert_eq!(board.ended(), 2);
}

#[tokio::test]
async fn a_wait_with_no_job_running_gets_the_newest_result() {
    let board = JobBoard::default();
    let first = start("echo first");
    board
        .register(&first, "echo first", JobOrigin::Explicit, "run-1")
        .expect("the first job");
    first.finished(Duration::from_secs(20)).await;
    // It ended unwaited and was told with the news.
    let news = board.take_news(&["run-1".to_string()]).own;
    assert_eq!(news.len(), 1);
    assert_eq!(news[0].id, 1);
    let second = start("echo second");
    let info = board
        .register(&second, "echo second", JobOrigin::Explicit, "run-1")
        .expect("the slot is free");
    assert_eq!(info.id, 2);
    second.finished(Duration::from_secs(20)).await;
    let ended = board.take_result().expect("a result");
    assert_eq!(ended.id, 2, "the job the model last started");
    assert_eq!(board.take_result().expect("the earlier one").id, 1);
    assert!(board.take_result().is_none());
}

#[tokio::test]
async fn a_result_is_taken_by_the_job_it_belongs_to() {
    let board = JobBoard::default();
    let first = start("echo first");
    board
        .register(&first, "echo first", JobOrigin::SoftLimit, "run-1")
        .expect("the first job");
    first.finished(Duration::from_secs(20)).await;
    // It ended unwaited: the next job takes the slot, and the first's
    // result is still there.
    let second = start("echo second");
    let info = board
        .register(&second, "echo second", JobOrigin::Explicit, "run-1")
        .expect("the slot is free once the first is over");
    assert_eq!(info.id, 2);
    second.finished(Duration::from_secs(20)).await;
    assert!(board.take_result_of(3).is_none(), "no such job");
    let ended = board.take_result_of(2).expect("the second's own result");
    assert_eq!(ended.id, 2);
    assert!(board.take_result_of(2).is_none(), "given once");
    // The first's is not lost to the second's wait.
    assert_eq!(board.take_result_of(1).expect("the first's").id, 1);
    assert!(board.take_result().is_none());
}

#[tokio::test]
async fn a_run_that_is_over_is_not_killed_again() {
    let run = start("true");
    run.finished(Duration::from_secs(20)).await;
    run.0.shared.kill();
    assert!(
        !run.0.shared.killed.load(Ordering::Relaxed),
        "its group id may be another process's now"
    );
    let board = JobBoard::default();
    board
        .register(&run, "true", JobOrigin::Explicit, "run-1")
        .expect("a job");
    board.kill_now();
    assert_eq!(board.ended(), 1, "retired, not signalled");
    assert!(!run.0.shared.killed.load(Ordering::Relaxed));
}

/// A sink that says when it was finished.
struct Finishing(Arc<AtomicBool>);

impl Sink for Finishing {
    fn bytes(&mut self, _: Stream, _: &[u8]) {}
    fn finish(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[tokio::test]
async fn a_released_run_stops_watching_its_group_and_finishes_its_sink() {
    let finished = Arc::new(AtomicBool::new(false));
    let mut command = tokio::process::Command::new("sh");
    command
        .arg("-c")
        .arg("sleep 30 > /dev/null 2>&1 &")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    own_process_group(&mut command);
    let child = command.spawn().expect("sh starts");
    let group = process_group_id(&child).expect("a group");
    let run = ShellProcess::spawn(
        child,
        Some(group),
        Some(Box::new(Finishing(finished.clone()))),
    );
    let phase = run.settled(Duration::from_secs(20)).await;
    assert!(matches!(phase, Phase::Left { .. }), "{phase:?}");
    assert!(!finished.load(Ordering::Relaxed), "still attached");
    run.release();
    for _ in 0..100 {
        if finished.load(Ordering::Relaxed) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(finished.load(Ordering::Relaxed), "the released run let go");
    assert!(
        matches!(run.phase(), Phase::Left { .. }),
        "it is not followed to its end"
    );
    assert!(group_alive(group), "what it left runs on");
    kill_process_group(group);
}

/// A stopped run takes its job with it: the whole group is killed, and
/// the end is no news and no `wait` result.
#[tokio::test]
async fn ending_a_run_kills_its_jobs_group_and_leaves_no_news() {
    let board = JobBoard::default();
    let run = start("sleep 300 & sleep 300");
    let group = run.0.shared.group.expect("a group");
    board
        .register(&run, "sleep 300 & sleep 300", JobOrigin::Explicit, "run-1")
        .expect("a job");
    assert!(group_alive(group));

    let ended = board.end_run("run-1");
    assert_eq!(ended.len(), 1);
    assert_eq!(
        (ended[0].id, ended[0].command.as_str()),
        (1, "sleep 300 & sleep 300")
    );
    ended[0].gone().await;
    assert!(run.is_done());
    for _ in 0..200 {
        if !group_alive(group) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!group_alive(group), "the group is dead, not only the shell");
    assert!(board.running().is_none());
    assert_eq!(board.ended(), 1, "it is an end, in the world's terms");
    let news = board.take_news(&["run-1".to_string()]);
    assert!(
        news.own.is_empty() && news.other.is_empty(),
        "its end is no news, to any run"
    );
    assert!(!board.unattended());
    assert!(board.take_result().is_none(), "and no `wait` result");
    assert!(board.subject().is_none());
    // Idempotent: a second call finds nothing to end.
    assert!(board.end_run("run-1").is_empty());
}

/// A job's end is told to the run that started it; another run is given
/// it apart, to record and not to say, and it is said once.
#[tokio::test]
async fn a_jobs_end_is_news_to_its_own_run_and_only_noted_for_another() {
    let board = JobBoard::default();
    let run = start("true");
    board
        .register(&run, "true", JobOrigin::Explicit, "run-1")
        .expect("a job");
    run.finished(Duration::from_secs(20)).await;

    let news = board.take_news(&["run-2".to_string()]);
    assert!(news.own.is_empty());
    assert_eq!(news.other.len(), 1);
    assert_eq!(news.other[0].run_id, "run-1");
    let again = board.take_news(&["run-1".to_string()]);
    assert!(again.own.is_empty() && again.other.is_empty(), "said once");
    assert_eq!(
        board.take_result().expect("`wait` still has it").id,
        1,
        "the result is there for whoever asks"
    );
}

/// A killed job does not hold the board's one slot while its group goes
/// down: the next job can start, and nothing says the old one still runs.
#[tokio::test]
async fn a_job_a_stop_killed_frees_the_slot_at_once() {
    let board = JobBoard::default();
    let run = start("sleep 300");
    board
        .register(&run, "sleep 300", JobOrigin::Explicit, "run-1")
        .expect("a job");
    let ended = board.end_run("run-1");
    assert_eq!(ended.len(), 1);
    // Without waiting for the group to be gone:
    assert!(board.running().is_none());
    assert!(board.current().is_none());
    assert!(board.subject().is_none());
    assert!(!board.unattended());
    let next = start("sleep 300");
    let info = board
        .register(&next, "sleep 300", JobOrigin::Explicit, "run-2")
        .expect("the slot is free for the next turn's job");
    assert_eq!(info.id, 2);
    assert_eq!(board.running().map(|job| job.id), Some(2));
    board.kill_now();
    next.finished(Duration::from_secs(20)).await;
    ended[0].gone().await;
}

/// A run that waited on, or sent the command of, another run's job is
/// told how it ended; the job stays the starter's for a stop.
#[tokio::test]
async fn a_run_that_took_an_interest_in_a_job_is_told_of_its_end() {
    let board = JobBoard::default();
    let run = start("true");
    board
        .register(&run, "true", JobOrigin::Explicit, "run-1")
        .expect("a job");
    board.note_interest("run-2");
    board.note_interest("run-2");
    board.note_waited("run-3");
    assert_eq!(
        board.running().expect("it runs").interested,
        ["run-2", "run-3"],
        "once each, and the starter is not listed"
    );
    run.finished(Duration::from_secs(20)).await;
    let news = board.take_news(&["run-2".to_string()]);
    assert_eq!(news.own.len(), 1, "the interested run is told");
    assert!(news.other.is_empty());
    // A run that resumes the starter's turn counts the starter as its own.
    let board = JobBoard::default();
    let run = start("true");
    board
        .register(&run, "true", JobOrigin::Explicit, "run-1")
        .expect("a job");
    run.finished(Duration::from_secs(20)).await;
    let news = board.take_news(&["run-4".to_string(), "run-1".to_string()]);
    assert_eq!(news.own.len(), 1, "a resumed turn's job is its own");
    // A stop of an interested run ends nothing.
    let board = JobBoard::default();
    let run = start("sleep 300");
    board
        .register(&run, "sleep 300", JobOrigin::Explicit, "run-1")
        .expect("a job");
    board.note_interest("run-2");
    assert!(board.end_run("run-2").is_empty());
    assert!(!run.is_done());
    board.kill_now();
    run.finished(Duration::from_secs(20)).await;
}

#[tokio::test]
async fn ending_a_run_leaves_another_runs_job_running() {
    let board = JobBoard::default();
    let run = start("sleep 300");
    board
        .register(&run, "sleep 300", JobOrigin::Explicit, "run-2")
        .expect("a job");
    assert!(board.end_run("run-1").is_empty());
    assert!(!run.is_done(), "another run's job runs on");
    assert_eq!(board.running().map(|job| job.id), Some(1));
    board.kill_now();
    run.finished(Duration::from_secs(20)).await;
}

/// A run that resumes an unfinished turn and is stopped ends what the
/// turn's earlier runs started too: they are one user turn.
#[tokio::test]
async fn ending_a_resuming_run_ends_the_jobs_of_the_turn_it_resumes() {
    let board = JobBoard::default();
    let failed = start("sleep 300");
    let group = failed.0.shared.group.expect("a group");
    board
        .register(&failed, "sleep 300", JobOrigin::Explicit, "run-1")
        .expect("a job");
    board.join_turn("run-2", &["run-1".to_string()]);
    // A run that does not resume the turn ends nothing of it.
    assert!(board.end_run("run-3").is_empty());
    assert!(group_alive(group));

    let ended = board.end_run("run-2");
    assert_eq!(ended.len(), 1, "the failed run's job ends with the turn");
    ended[0].gone().await;
    assert!(failed.is_done());
    for _ in 0..200 {
        if !group_alive(group) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!group_alive(group), "the whole group is dead");
    let news = board.take_news(&["run-1".to_string(), "run-2".to_string()]);
    assert!(news.own.is_empty() && news.other.is_empty(), "no news");
    assert!(board.end_run("run-2").is_empty(), "once");
}

/// A job of a run outside the stopped run's turn survives, even one the
/// stopped run waited on; what the turn's runs finished and nobody was
/// told is silenced.
#[tokio::test]
async fn ending_a_resuming_run_leaves_jobs_of_other_turns_running() {
    let board = JobBoard::default();
    let earlier = start("sleep 300");
    board
        .register(&earlier, "sleep 300", JobOrigin::Explicit, "run-0")
        .expect("a job");
    board.note_waited("run-2");
    board.join_turn("run-2", &["run-1".to_string()]);
    assert!(
        board.end_run("run-2").is_empty(),
        "run-0 is not of the turn"
    );
    assert!(!earlier.is_done(), "an earlier turn's job runs on");
    board.kill_now();
    earlier.finished(Duration::from_secs(20)).await;

    let board = JobBoard::default();
    let done = start("echo done");
    board
        .register(&done, "echo done", JobOrigin::Explicit, "run-1")
        .expect("a job");
    done.finished(Duration::from_secs(20)).await;
    board.join_turn("run-2", &["run-1".to_string()]);
    assert!(board.end_run("run-2").is_empty(), "nothing was running");
    let news = board.take_news(&["run-2".to_string(), "run-1".to_string()]);
    assert!(news.own.is_empty() && news.other.is_empty(), "silenced");
    assert_eq!(
        board.take_result().expect("still waitable").id,
        1,
        "the turn resumes, and the result of what finished is there"
    );
}

/// What the run's jobs ended with before the stop is no news, since the
/// run that would have heard it is gone, but the result stays for `wait`:
/// the next message resumes the turn. Only the job the stop killed has
/// none.
#[tokio::test]
async fn ending_a_run_silences_its_earlier_ended_jobs_and_keeps_their_results() {
    let board = JobBoard::default();
    let first = start("echo first");
    board
        .register(&first, "echo first", JobOrigin::Explicit, "run-1")
        .expect("a job");
    first.finished(Duration::from_secs(20)).await;
    let second = start("echo second");
    board
        .register(&second, "echo second", JobOrigin::Explicit, "run-2")
        .expect("the slot is free once the first is over");
    second.finished(Duration::from_secs(20)).await;

    assert!(board.end_run("run-1").is_empty(), "nothing was running");
    let news = board.take_news(&["run-2".to_string()]);
    assert!(news.other.is_empty(), "run-1's end is no news to anyone");
    assert_eq!(news.own.len(), 1, "only the other run's end is news");
    assert_eq!((news.own[0].id, news.own[0].run_id.as_str()), (2, "run-2"));
    assert_eq!(
        board.take_result_of(1).expect("kept, waitable").id,
        1,
        "run-1's result was not discarded"
    );
    assert_eq!(board.take_result_of(2).expect("the other's").id, 2);
}

/// The job a stop killed has no result, and a `wait` does not look past
/// it for an older, untaken one (a stale run of the same command).
#[tokio::test]
async fn a_wait_does_not_fall_back_past_a_job_the_stop_killed() {
    let board = JobBoard::default();
    let old = start("echo old");
    board
        .register(&old, "sleep 300", JobOrigin::Explicit, "run-0")
        .expect("a job");
    old.finished(Duration::from_secs(20)).await;
    let live = start("sleep 300");
    board
        .register(&live, "sleep 300", JobOrigin::Explicit, "run-1")
        .expect("the slot is free");
    let ended = board.end_run("run-1");
    assert_eq!(ended.len(), 1);

    let last = board.last_finished().expect("it is filed");
    assert!(last.stopped_with_turn && last.stopped);
    assert_eq!(last.id, 2);
    assert!(board.take_result().is_none(), "no result, and none older");
    assert!(board.subject().is_none(), "and nothing to wait for");
    assert_eq!(
        board.take_result_of(1).expect("asked for by id").id,
        1,
        "the older result is still there by its id"
    );
    ended[0].gone().await;
}

/// A deny that ended the turn is not a stop: the job stays, as it does for
/// a failed turn, for the next message; a stop of another run still ends it.
#[tokio::test]
async fn a_deny_keeps_the_runs_job_and_a_later_stop_ends_it() {
    let board = JobBoard::default();
    let run = start("sleep 300");
    board
        .register(&run, "sleep 300", JobOrigin::Explicit, "run-1")
        .expect("a job");
    board.note_denied("run-1");
    assert!(board.end_run("run-1").is_empty(), "a deny ends nothing");
    assert!(board.end_run("run-1").is_empty(), "however often asked");
    assert!(!run.is_done());
    assert_eq!(board.running().map(|job| job.id), Some(1));
    // The next message resumes the turn as run-2; stopping it kills the job.
    board.join_turn("run-2", &["run-1".to_string()]);
    let ended = board.end_run("run-2");
    assert_eq!(ended.len(), 1, "a stop of the resuming run ends it");
    ended[0].gone().await;
    assert!(run.is_done());
}

#[test]
fn the_board_is_the_sessions_own() {
    let state = SessionState::new();
    assert!(JobBoard::existing(&state).is_none());
    let board = JobBoard::of(&state);
    assert!(Arc::ptr_eq(&board, &JobBoard::of(&state)));
    assert!(!board.is_one_shot());
    board.set_one_shot();
    assert!(JobBoard::of(&state).is_one_shot());
    let other = SessionState::new();
    assert!(!JobBoard::of(&other).is_one_shot(), "per session");
}

#[tokio::test]
async fn the_subject_is_the_running_job_else_the_newest_result_not_given() {
    let board = JobBoard::default();
    assert!(board.subject().is_none());
    let first = start("echo first");
    board
        .register(&first, "echo first", JobOrigin::Explicit, "run-1")
        .expect("a job");
    first.finished(Duration::from_secs(20)).await;
    assert_eq!(board.subject(), Some((1, "echo first".to_string())));
    let second = start("sleep 30");
    board
        .register(&second, "sleep 30", JobOrigin::Explicit, "run-1")
        .expect("the slot is free");
    assert_eq!(board.subject(), Some((2, "sleep 30".to_string())));
    board.stop().await.expect("stopped");
    // The stop gave its result: the first's is the one not yet given.
    assert_eq!(board.subject(), Some((1, "echo first".to_string())));
    assert!(board.take_result().is_some(), "and subject took nothing");
    assert!(board.subject().is_none());
}
