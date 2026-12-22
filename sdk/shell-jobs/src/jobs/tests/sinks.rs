//! A sink attached to a run: what it is given from its mark, when it is finished, a race.

use super::*;

/// A sink that keeps what it is given and whether it was finished.
#[derive(Clone, Default)]
struct Heard {
    out: Arc<Mutex<Vec<u8>>>,
    err: Arc<Mutex<Vec<u8>>>,
    done: Arc<AtomicBool>,
}

impl Sink for Heard {
    fn bytes(&mut self, stream: Stream, bytes: &[u8]) {
        let kept = match stream {
            Stream::Out => &self.out,
            Stream::Err => &self.err,
        };
        kept.lock().unwrap().extend_from_slice(bytes);
    }
    fn finish(&mut self) {
        self.done.store(true, Ordering::Relaxed);
    }
}

impl Heard {
    fn out(&self) -> String {
        text(&self.out.lock().unwrap())
    }
    fn err(&self) -> String {
        text(&self.err.lock().unwrap())
    }
}

/// `path` as a word of a script: with `/`, which Git Bash reads too, quoted.
fn word(path: &std::path::Path) -> String {
    format!("'{}'", path.display().to_string().replace('\\', "/"))
}

async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    for _ in 0..500 {
        if ready() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never: {what}");
}

#[tokio::test]
async fn an_attached_sink_gets_what_was_written_from_its_mark_and_then_what_comes() {
    let dir = tempfile::tempdir().unwrap();
    let (go, then) = (dir.path().join("go"), dir.path().join("then"));
    let wait_for =
        |file: &std::path::Path| format!("while [ ! -e {} ]; do sleep 0.02; done", word(file));
    let run = start(&format!(
        "echo one; {}; echo oops >&2; {}; echo two",
        wait_for(&go),
        wait_for(&then)
    ));
    until("the first line is kept", || run.output().stdout == b"one\n").await;
    let board = JobBoard::default();
    board
        .register(&run, "job", JobOrigin::Explicit, "run-1")
        .expect("a job");
    // The model has seen `one`: the mark is after it.
    assert_eq!(text(&board.take_unseen_output().stdout), "one\n");
    let heard = Heard::default();
    run.attach(Box::new(heard.clone()), board.unseen_cursor());
    assert_eq!(heard.out(), "", "what was seen is not replayed");
    std::fs::write(&go, "").unwrap();
    until("oops arrives", || heard.err() == "oops\n").await;
    std::fs::write(&then, "").unwrap();
    run.finished(Duration::from_secs(20)).await;
    assert_eq!(heard.out(), "two\n", "the rest arrives once");
    assert_eq!(heard.err(), "oops\n");
    assert!(heard.done.load(Ordering::Relaxed), "the end finishes it");
    // The peek does not move the mark: the model still has not seen it.
    assert_eq!(text(&board.take_unseen_output().stdout), "two\n");
}

#[tokio::test]
async fn an_attached_sink_is_given_what_the_mark_leaves_out_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let hold = dir.path().join("hold");
    let run = start(&format!(
        "echo one; echo oops >&2; while [ ! -e {} ]; do sleep 0.02; done",
        word(&hold)
    ));
    until("both are kept", || {
        run.output().stdout == b"one\n" && run.output().stderr == b"oops\n"
    })
    .await;
    let heard = Heard::default();
    run.attach(Box::new(heard.clone()), Cursor::default());
    assert_eq!(
        (heard.out().as_str(), heard.err().as_str()),
        ("one\n", "oops\n")
    );
    run.detach();
    std::fs::write(&hold, "").unwrap();
    run.finished(Duration::from_secs(20)).await;
}

#[tokio::test]
async fn a_sink_attached_to_a_run_that_is_over_gets_the_rest_and_is_finished() {
    let run = start("echo all; echo bad >&2");
    run.finished(Duration::from_secs(20)).await;
    let heard = Heard::default();
    run.attach(Box::new(heard.clone()), Cursor::default());
    assert_eq!(heard.out(), "all\n");
    assert_eq!(heard.err(), "bad\n");
    assert!(heard.done.load(Ordering::Relaxed));
}

/// `drive` closes the sink and then says `Done`: a sink attached in
/// between is finished at once, not kept for a run that has no more to
/// say. (The close is made by hand here, the run still going, to be there
/// between the two.)
#[tokio::test]
async fn a_sink_attached_after_the_run_closed_its_sink_is_finished_at_once() {
    let run = start("echo before; sleep 30");
    until("the line is kept", || run.output().stdout == b"before\n").await;
    run.0.shared.close_sink();
    assert!(!run.is_done(), "the end has not been told yet");
    let heard = Heard::default();
    run.attach(Box::new(heard.clone()), Cursor::default());
    assert_eq!(heard.out(), "before\n", "it gets what was written");
    assert!(heard.done.load(Ordering::Relaxed), "and is not kept");
    assert!(run.0.shared.sink.lock().unwrap().is_none());
}

#[tokio::test]
async fn a_detached_sink_is_finished_and_hears_no_more() {
    let dir = tempfile::tempdir().unwrap();
    let go = dir.path().join("go");
    let run = start(&format!(
        "while [ ! -e {go} ]; do sleep 0.02; done; echo late",
        go = word(&go)
    ));
    let heard = Heard::default();
    run.attach(Box::new(heard.clone()), Cursor::default());
    run.detach();
    assert!(heard.done.load(Ordering::Relaxed));
    std::fs::write(&go, "").unwrap();
    run.finished(Duration::from_secs(20)).await;
    assert_eq!(heard.out(), "");
    assert_eq!(text(&run.output().stdout), "late\n", "the run kept it");
}

/// Output that arrives while a sink attaches is replayed or sent, once.
#[tokio::test]
async fn bytes_that_race_an_attach_are_neither_lost_nor_doubled() {
    let run = start("i=0; while [ $i -lt 400 ]; do echo line$i; i=$((i+1)); done");
    let heard = Heard::default();
    run.attach(Box::new(heard.clone()), Cursor::default());
    run.finished(Duration::from_secs(20)).await;
    let expected = (0..400).fold(String::new(), |all, i| format!("{all}line{i}\n"));
    assert_eq!(heard.out(), expected);
}
