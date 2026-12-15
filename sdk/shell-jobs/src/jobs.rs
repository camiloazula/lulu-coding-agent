//! A shell command that outlives the call that started it: the session's job.
//!
//! Every command the `bash` tool runs is a [`ShellProcess`]: a spawned process whose
//! output is kept as it comes, in memory the call does not own. The call waits
//! on it for its foreground budget and, when the command is still going, hands
//! it to the session's [`JobBoard`], which keeps it as the session's one job.
//! The board lives in the session's [`SessionState`], so a job outlives the
//! call and a turn that ends or fails, and dies with the session: dropping the
//! last handle of a run kills its whole process group. A job knows the run
//! (`run_id`) that started it, and a run the user stops ends its job with it,
//! and the job of any run of the unfinished turn it resumes
//! ([`JobBoard::end_run`], [`JobBoard::join_turn`]): stop means stop, and
//! what that cannot reach is said there. A run that `wait`s on a job or sends its command again is
//! recorded as interested in it ([`JobReport::interested`]); the runs a run
//! counts as its own (itself, and the runs of the unfinished turn it resumes)
//! are told of the end of the jobs they started or took an interest in
//! ([`JobBoard::take_news`]).
//!
//! The io capability owns the process (what runs, in what sandbox, what the
//! model is told of it); this module owns what both it and the run loop need
//! to agree on: how a run is kept, when it counts as over, and what the board
//! says of the job (`docs/design/tool-metadata.md`, "Jobs").

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::{watch, Notify};

use crate::process::{kill_process_group, GroupWatch, MAX_STREAM_BYTES};
use crate::RecoverPoisonedLock;
use crate::SessionState;

/// The line the wrapper around a command prints last but one: where the shell
/// ended (`pwd`). The io capability writes it and reads it back; no output
/// shown to the model or the user holds it.
pub const CWD_MARKER: &str = "__LULU_CWD__:";

/// The line after the working directory's: the exit code of each stage of the
/// command's last pipeline, space-separated.
pub const PIPE_MARKER: &str = "__LULU_PIPE__:";

/// Where the session's board is kept in its [`SessionState`].
const OWNER: &str = "jobs";
const BOARD: &str = "board";

/// How long the pipes of a shell that has exited are given to drain before
/// the run counts what is left of them as held by someone else.
const PIPE_GRACE: Duration = Duration::from_millis(400);

/// How often a run whose shell has exited looks at what it left running, for
/// the first [`FAST_POLL_FOR`] of it, and how often after that: a server
/// left running for an hour is looked at once a second, not ten times.
const GROUP_POLL: Duration = Duration::from_millis(100);
const SLOW_POLL: Duration = Duration::from_secs(1);
const FAST_POLL_FOR: Duration = Duration::from_secs(5);

/// How long a stopped run is given to be seen as over.
const STOP_GRACE: Duration = Duration::from_secs(2);

/// Most finished jobs the board keeps for `wait` and the next request.
const KEPT_FINISHED: usize = 8;

/// The bytes of a stream kept from its start, and from its end: the middle of
/// an output beyond [`MAX_STREAM_BYTES`] is what is dropped, since a command
/// whose output is cut by `| tail` is read for its end.
const HEAD_BYTES: usize = MAX_STREAM_BYTES / 4;
const TAIL_BYTES: usize = MAX_STREAM_BYTES / 4;

/// Which of a command's two streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Out,
    Err,
}

/// Where a run's output goes as it arrives, while a call is attached to it
/// (`ToolProgress`): the io capability's line reporter.
pub trait Sink: Send {
    /// The next bytes of `stream`.
    fn bytes(&mut self, stream: Stream, bytes: &[u8]);
    /// The run is over, or the call let go of it: report what is held.
    fn finish(&mut self);
}

/// One stream's bytes: the start of it, and the end of it.
#[derive(Default)]
struct Capture {
    head: Vec<u8>,
    tail: Vec<u8>,
    total: u64,
}

impl Capture {
    fn push(&mut self, bytes: &[u8]) {
        let mut rest = bytes;
        if self.head.len() < HEAD_BYTES {
            let take = (HEAD_BYTES - self.head.len()).min(rest.len());
            self.head.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
        }
        if !rest.is_empty() {
            self.tail.extend_from_slice(rest);
            if self.tail.len() > TAIL_BYTES * 2 {
                let drop = self.tail.len() - TAIL_BYTES;
                self.tail.drain(..drop);
            }
        }
        self.total += bytes.len() as u64;
    }

    /// Where the kept tail starts, counted in bytes of the whole stream.
    fn tail_start(&self) -> u64 {
        self.total - self.tail.len() as u64
    }

    /// What the stream wrote from byte `from` on, and the new position. A
    /// stretch dropped from the middle shows as a line saying how long.
    fn since(&self, from: u64) -> (Vec<u8>, u64) {
        let mut out = Vec::new();
        let head_end = self.head.len() as u64;
        if from < head_end {
            out.extend_from_slice(&self.head[usize::try_from(from).unwrap_or(0)..]);
        }
        let tail_start = self.tail_start();
        let seen = from.max(head_end);
        if tail_start > seen {
            out.extend_from_slice(format!("\n[{} bytes omitted]\n", tail_start - seen).as_bytes());
        }
        let from_tail = from.max(tail_start) - tail_start;
        if from_tail < self.tail.len() as u64 {
            out.extend_from_slice(&self.tail[usize::try_from(from_tail).unwrap_or(0)..]);
        }
        (out, self.total)
    }
}

/// How far a reader has read a run's two streams.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cursor {
    out: u64,
    err: u64,
}

/// What a run's streams wrote, as text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Where a run is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The shell is running.
    Running,
    /// The shell has exited and something it started still runs in its
    /// process group. `pipes_open` says that it holds the output pipes.
    Left { code: Option<i32>, pipes_open: bool },
    /// Nothing of the run is left. `code` is the shell's exit code (`None`
    /// for a shell a signal ended); `killed` that [`ShellProcess::kill`] ended it.
    Done { code: Option<i32>, killed: bool },
}

struct Shared {
    out: Mutex<Capture>,
    err: Mutex<Capture>,
    phase: watch::Sender<Phase>,
    kill: Notify,
    killed: AtomicBool,
    /// [`ShellProcess::release`]: the process is let go, and nothing watches it.
    released: AtomicBool,
    release: Notify,
    sink: Mutex<Option<Box<dyn Sink>>>,
    /// The run's own last word to its sink was said ([`Self::close_sink`]): no
    /// sink is shown anything after it. Written and read with `sink` locked,
    /// so a sink [`ShellProcess::attach`] installs is either finished by the close or
    /// told of it, and never left holding on to a run that has ended.
    closed: AtomicBool,
    group: Option<i32>,
}

impl Shared {
    /// Keep `bytes`, and show them to the sink that is attached. The sink's
    /// lock is taken first and held across the capture, the order
    /// [`ShellProcess::attach`] takes them in: a byte is either in what `attach`
    /// replays or sent to the sink after it, never both and never neither.
    fn push(&self, stream: Stream, bytes: &[u8]) {
        let capture = match stream {
            Stream::Out => &self.out,
            Stream::Err => &self.err,
        };
        let mut sink = self.sink.lock().recover_poisoned();
        capture.lock().recover_poisoned().push(bytes);
        if let Some(sink) = sink.as_mut() {
            sink.bytes(stream, bytes);
        }
    }

    fn finish_sink(&self) {
        if let Some(mut sink) = self.sink.lock().recover_poisoned().take() {
            sink.finish();
        }
    }

    /// The run has no more to show: finish the sink, and let no other be
    /// attached to wait for what will not come.
    fn close_sink(&self) {
        let mut slot = self.sink.lock().recover_poisoned();
        self.closed.store(true, Ordering::Relaxed);
        if let Some(mut sink) = slot.take() {
            sink.finish();
        }
    }

    /// Kill the process group. A run that is over kills nothing: its group
    /// id may be another process's by now.
    fn kill(&self) {
        if matches!(*self.phase.borrow(), Phase::Done { .. }) {
            return;
        }
        self.killed.store(true, Ordering::Relaxed);
        if let Some(group) = self.group {
            kill_process_group(group);
        }
        self.kill.notify_one();
    }
}

struct Inner {
    shared: Arc<Shared>,
    phase: watch::Receiver<Phase>,
    started: Instant,
}

impl Drop for Inner {
    /// Dropping the last handle kills the process group, unless the run was
    /// let go ([`ShellProcess::release`]) or is over.
    fn drop(&mut self) {
        if !self.shared.released.load(Ordering::Relaxed) {
            self.shared.kill();
        }
    }
}

/// A process the session started, and what it has written. A handle is cheap
/// to clone; the process is killed, with everything its shell started, when
/// the last handle is dropped before the run is over ([`Self::release`]
/// leaves it running instead).
#[derive(Clone)]
pub struct ShellProcess(Arc<Inner>);

impl ShellProcess {
    /// Keep `child` as a run. Its pipes are read as it runs, and `sink`, when
    /// there is one, sees the bytes as they come. `group` is the process group
    /// the child leads ([`crate::process::process_group_id`]), which a kill
    /// signals whole. Needs a tokio runtime.
    ///
    /// # Panics
    ///
    /// Never for a child with piped output, which the caller set.
    #[must_use]
    pub fn spawn(
        mut child: tokio::process::Child,
        group: Option<i32>,
        sink: Option<Box<dyn Sink>>,
    ) -> Self {
        let (phase_tx, phase_rx) = watch::channel(Phase::Running);
        let shared = Arc::new(Shared {
            out: Mutex::default(),
            err: Mutex::default(),
            phase: phase_tx,
            kill: Notify::new(),
            killed: AtomicBool::new(false),
            released: AtomicBool::new(false),
            release: Notify::new(),
            sink: Mutex::new(sink),
            closed: AtomicBool::new(false),
            group,
        });
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        tokio::spawn(drive(child, stdout, stderr, shared.clone()));
        Self(Arc::new(Inner {
            shared,
            phase: phase_rx,
            started: Instant::now(),
        }))
    }

    /// Where the run is now.
    #[must_use]
    pub fn phase(&self) -> Phase {
        *self.0.phase.borrow()
    }

    /// How long the run has been going.
    #[must_use]
    pub fn elapsed(&self) -> Duration {
        self.0.started.elapsed()
    }

    /// Whether the run is over: nothing of it is left.
    #[must_use]
    pub fn is_done(&self) -> bool {
        matches!(self.phase(), Phase::Done { .. })
    }

    /// Wait until the run is no longer [`Phase::Running`], or `within` has
    /// passed, and say where it is.
    pub async fn settled(&self, within: Duration) -> Phase {
        let mut phase = self.0.phase.clone();
        let settled = tokio::time::timeout(
            within,
            phase.wait_for(|phase| !matches!(phase, Phase::Running)),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .map(|phase| *phase);
        settled.unwrap_or_else(|| self.phase())
    }

    /// Wait until the run is over, or `within` has passed, and say where it
    /// is.
    pub async fn finished(&self, within: Duration) -> Phase {
        let mut phase = self.0.phase.clone();
        let over = tokio::time::timeout(
            within,
            phase.wait_for(|phase| matches!(phase, Phase::Done { .. })),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .map(|phase| *phase);
        over.unwrap_or_else(|| self.phase())
    }

    /// Kill the process group, and wait a moment for the run to be over.
    pub async fn kill(&self) -> Phase {
        self.0.shared.kill();
        self.finished(STOP_GRACE).await
    }

    /// Let the process run on when the last handle is dropped. Nothing
    /// watches it from here on: the run stops looking at its group, and what
    /// is shown of its output ends.
    pub fn release(&self) {
        self.0.shared.released.store(true, Ordering::Relaxed);
        self.0.shared.release.notify_one();
    }

    /// Stop showing the output to the call that was attached: what is held
    /// is reported, and later output only goes to the run's own record.
    pub fn detach(&self) {
        self.0.shared.finish_sink();
    }

    /// Show the output to a call that did not start the run (`wait`): what the
    /// streams wrote from `from_cursor` on is given to `sink` at once, and what they
    /// write after that as it comes, until [`Self::detach`] or the end of the
    /// run. A run that is over gives what is left and finishes `sink`. A sink
    /// already attached is finished first.
    pub fn attach(&self, mut sink: Box<dyn Sink>, mut from_cursor: Cursor) {
        let mut slot = self.0.shared.sink.lock().recover_poisoned();
        let seen = self.output_since(&mut from_cursor);
        if !seen.stdout.is_empty() {
            sink.bytes(Stream::Out, &seen.stdout);
        }
        if !seen.stderr.is_empty() {
            sink.bytes(Stream::Err, &seen.stderr);
        }
        if let Some(mut old) = slot.take() {
            old.finish();
        }
        // The run's end is looked at under the sink's lock, as the run's
        // last finish of its sink is made: a run that is `Done` but has not
        // closed its sink yet is still closed by it, and one that has closed
        // it is over for this sink too. `drive` closes before it says `Done`.
        if self.0.shared.closed.load(Ordering::Relaxed) {
            sink.finish();
        } else {
            *slot = Some(sink);
        }
    }

    /// What the streams wrote from `cursor` on, and the cursor moved to the
    /// end of it.
    #[must_use]
    pub fn output_since(&self, cursor: &mut Cursor) -> Output {
        let (stdout, out) = self
            .0
            .shared
            .out
            .lock()
            .recover_poisoned()
            .since(cursor.out);
        let (stderr, err) = self
            .0
            .shared
            .err
            .lock()
            .recover_poisoned()
            .since(cursor.err);
        cursor.out = out;
        cursor.err = err;
        Output { stdout, stderr }
    }

    /// Everything the streams kept.
    #[must_use]
    pub fn output(&self) -> Output {
        self.output_since(&mut Cursor::default())
    }
}

/// Read `pipe` into the run's record until it closes.
async fn read_pipe(
    mut pipe: impl tokio::io::AsyncRead + Unpin,
    shared: Arc<Shared>,
    stream: Stream,
) {
    use tokio::io::AsyncReadExt as _;
    let mut chunk = [0u8; 8192];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => shared.push(stream, &chunk[..n]),
        }
    }
}

/// The task that owns the child: it reads the pipes, waits for the shell, and
/// then for what the shell left in its group, and reports each step as the
/// run's [`Phase`].
async fn drive(
    mut child: tokio::process::Child,
    stdout: Option<tokio::process::ChildStdout>,
    stderr: Option<tokio::process::ChildStderr>,
    shared: Arc<Shared>,
) {
    let mut readers = tokio::spawn({
        let shared = shared.clone();
        async move {
            tokio::join!(
                async {
                    if let Some(pipe) = stdout {
                        read_pipe(pipe, shared.clone(), Stream::Out).await;
                    }
                },
                async {
                    if let Some(pipe) = stderr {
                        read_pipe(pipe, shared.clone(), Stream::Err).await;
                    }
                },
            );
        }
    });
    let status = tokio::select! {
        status = child.wait() => status,
        () = shared.kill.notified() => {
            let _ = child.start_kill();
            child.wait().await
        }
    };
    let code = status.ok().and_then(|status| status.code());
    // What the shell wrote last is still in the pipes: they are given a
    // moment to drain, and one something else holds open is not waited for.
    let mut drained = tokio::time::timeout(PIPE_GRACE, &mut readers).await.is_ok();
    let mut watch = shared.group.map(GroupWatch::new);
    let alive = |watch: &mut Option<GroupWatch>| watch.as_mut().is_some_and(GroupWatch::alive);
    if alive(&mut watch) {
        let _ = shared.phase.send(Phase::Left {
            code,
            pipes_open: !drained,
        });
        let began = Instant::now();
        loop {
            if shared.released.load(Ordering::Relaxed) {
                // Nothing is told of it any more: the run ends here, and
                // what it left runs on, untracked. A pipe it still holds goes
                // on being read (and kept, within the capture's bounds) until
                // it closes: a process that writes to a pipe nobody reads dies
                // of it.
                shared.close_sink();
                return;
            }
            drained = drained || readers.is_finished();
            let running = alive(&mut watch);
            if drained && !running {
                break;
            }
            if !drained && !running {
                // Nothing runs in the group, and a pipe is still held.
                drained = tokio::time::timeout(PIPE_GRACE, &mut readers).await.is_ok();
                break;
            }
            let killed = shared.killed.load(Ordering::Relaxed);
            if killed && running {
                // A killed run kills again while its group lives: a process
                // that joined the group after the kill (a child forked across
                // it, which macOS does not stop) dies at the next look. The
                // group is the run's while something runs in it.
                if let Some(group) = shared.group {
                    kill_process_group(group);
                }
            }
            // A kill is looked at closely; a long-lived server is not.
            let poll = if killed || began.elapsed() < FAST_POLL_FOR {
                GROUP_POLL
            } else {
                SLOW_POLL
            };
            tokio::select! {
                () = tokio::time::sleep(poll) => {}
                () = shared.kill.notified() => {}
                () = shared.release.notified() => {}
            }
        }
    }
    if !drained {
        readers.abort();
    }
    shared.close_sink();
    let killed = shared.killed.load(Ordering::Relaxed);
    let _ = shared.phase.send(Phase::Done { code, killed });
}

/// What the board says of a job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobReport {
    pub id: u32,
    pub command: String,
    pub origin: JobOrigin,
    /// How long it has run.
    pub elapsed: Duration,
    /// The model has called `wait` on it.
    pub waited: bool,
    /// The run (one `Run` of the agent's loop, one model turn's pass) that
    /// started it. It owns the job (a stop of that run ends it), and it is
    /// told of how the job ended.
    pub run_id: String,
    /// The other runs that took an interest in the job: one that `wait`ed on
    /// it or sent its command again. They are told of its end, and its
    /// running holds their answers, as the owner's do; they do not own it.
    pub interested: Vec<String>,
}

impl JobReport {
    /// Whether the job is news to a run that counts the runs `runs` as its
    /// own: one of them started it or took an interest in it.
    #[must_use]
    pub fn concerns(&self, runs: &[String]) -> bool {
        concerns(&self.run_id, &self.interested, runs)
    }
}

fn concerns(owner: &str, interested: &[String], runs: &[String]) -> bool {
    runs.iter()
        .any(|run| run == owner || interested.contains(run))
}

/// How a command became the session's job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobOrigin {
    /// The model asked for it (`background`).
    Explicit,
    /// It was still running when its foreground budget ended.
    SoftLimit,
    /// Its shell exited and left a process in its group.
    Adopted,
}

impl JobOrigin {
    /// The word for it in logs and the trace.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Explicit => "explicit",
            Self::SoftLimit => "soft_limit",
            Self::Adopted => "adopted",
        }
    }
}

struct Job {
    info: JobReport,
    run: ShellProcess,
    started: Instant,
    /// How much of its output the model has been shown.
    cursor: Cursor,
}

/// The ended jobs not yet told of ([`JobBoard::take_news`]).
#[derive(Default)]
pub struct News {
    /// Ended jobs the asking run started.
    pub own: Vec<Finished>,
    /// Ended jobs another run started.
    pub other: Vec<Finished>,
}

/// A job a stopped run ended ([`JobBoard::end_run`]).
pub struct EndedWithRun {
    pub id: u32,
    pub command: String,
    /// How long it had run.
    pub elapsed: Duration,
    run: ShellProcess,
}

impl EndedWithRun {
    /// Wait a moment for the job's process group to be gone.
    pub async fn gone(&self) {
        let _ = self.run.finished(STOP_GRACE).await;
    }
}

/// A job that has ended, as `wait` and the next request report it.
#[derive(Clone)]
pub struct Finished {
    pub id: u32,
    pub command: String,
    pub origin: JobOrigin,
    /// How long it ran.
    pub elapsed: Duration,
    /// The shell's exit code; `None` for a shell a signal ended.
    pub code: Option<i32>,
    /// A `stop` (or the harness) ended it.
    pub stopped: bool,
    /// The user's stop of the turn killed it ([`JobBoard::end_run`]): it has
    /// no result, and the model was never told. Not a `stop` call's end.
    pub stopped_with_turn: bool,
    /// The model has called `wait` on it.
    pub waited: bool,
    /// The run that started it.
    pub run_id: String,
    /// The runs that took an interest in it ([`JobReport::interested`]).
    pub interested: Vec<String>,
    run: ShellProcess,
    /// Its result has been given to the model, whole.
    taken: bool,
    /// The next request has said that it ended.
    told: bool,
}

impl Finished {
    /// Whether its end is news to a run that counts the runs `runs` as its
    /// own ([`JobReport::concerns`]).
    #[must_use]
    pub fn concerns(&self, runs: &[String]) -> bool {
        concerns(&self.run_id, &self.interested, runs)
    }

    /// Everything the job kept.
    #[must_use]
    pub fn output(&self) -> Output {
        self.run.output()
    }

    /// The last `lines` lines the job wrote (stdout and stderr, in that
    /// order), without the wrapper's own lines.
    #[must_use]
    pub fn tail(&self, lines: usize) -> String {
        let output = self.run.output();
        let mut all: Vec<String> = Vec::new();
        for bytes in [&output.stdout, &output.stderr] {
            all.extend(
                String::from_utf8_lossy(bytes)
                    .lines()
                    .filter(|line| !line.starts_with(CWD_MARKER) && !line.starts_with(PIPE_MARKER))
                    .filter(|line| !line.trim().is_empty())
                    .map(str::to_string),
            );
        }
        let skip = all.len().saturating_sub(lines);
        all[skip..].join("\n")
    }
}

#[derive(Default)]
struct State {
    last_id: u32,
    job: Option<Job>,
    finished: VecDeque<Finished>,
    /// How many jobs have ended in the session: a change in the world.
    ended: u64,
    /// The run that resumes an unfinished turn, and the runs of that turn
    /// ([`JobBoard::join_turn`]): a stop of the run ends the jobs of all.
    turn: Option<(String, Vec<String>)>,
    /// The run whose turn the user's deny ended ([`JobBoard::note_denied`]).
    denied: Option<String>,
}

/// The session's one job, and the ones that ended. Kept in the session's
/// [`SessionState`] ([`Self::of`]).
#[derive(Default)]
pub struct JobBoard {
    state: Mutex<State>,
    /// The session runs one prompt and the process ends with it.
    one_shot: AtomicBool,
}

/// What a request to start a job was answered with when one already runs.
pub type Busy = JobReport;

impl JobBoard {
    /// The session's board, made on first use.
    #[must_use]
    pub fn of(state: &SessionState) -> Arc<Self> {
        state.get_or_insert_with(OWNER, BOARD, Self::default)
    }

    /// The session's board, when it has ever had one.
    #[must_use]
    pub fn existing(state: &SessionState) -> Option<Arc<Self>> {
        state.get(OWNER, BOARD)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().recover_poisoned()
    }

    /// Move a job that is over to the ended ones.
    fn retire(state: &mut State) {
        let over = state.job.as_ref().is_some_and(|job| job.run.is_done());
        if !over {
            return;
        }
        if let Some(job) = state.job.take() {
            let (code, stopped) = match job.run.phase() {
                Phase::Done { code, killed } => (code, killed),
                _ => (None, false),
            };
            Self::file(state, job, code, stopped, false);
        }
    }

    /// Move `job`, which ended, to the ended ones. A `silent` end (the job
    /// ended with the run that owned it) is never news and never a `wait`
    /// result: nobody is left to be told.
    fn file(state: &mut State, job: Job, code: Option<i32>, stopped: bool, silent: bool) {
        state.ended += 1;
        state.finished.push_back(Finished {
            id: job.info.id,
            command: job.info.command,
            origin: job.info.origin,
            elapsed: job.started.elapsed(),
            code,
            stopped,
            stopped_with_turn: silent,
            waited: job.info.waited,
            run_id: job.info.run_id,
            interested: job.info.interested,
            run: job.run,
            taken: silent,
            told: silent,
        });
        while state.finished.len() > KEPT_FINISHED {
            state.finished.pop_front();
        }
    }

    /// Make `run`, which runs `command` for the agent's run `run_id`, the
    /// session's job. When a job already runs, nothing changes and the answer
    /// is that job.
    ///
    /// # Errors
    ///
    /// The running job, when there is one.
    pub fn register(
        &self,
        run: &ShellProcess,
        command: &str,
        origin: JobOrigin,
        run_id: &str,
    ) -> Result<JobReport, Busy> {
        let mut state = self.lock();
        Self::retire(&mut state);
        if let Some(job) = &state.job {
            return Err(Self::info_of(job));
        }
        state.last_id += 1;
        let info = JobReport {
            id: state.last_id,
            command: command.to_string(),
            origin,
            elapsed: run.elapsed(),
            waited: false,
            run_id: run_id.to_string(),
            interested: Vec::new(),
        };
        state.job = Some(Job {
            info: info.clone(),
            run: run.clone(),
            started: Instant::now()
                .checked_sub(run.elapsed())
                .unwrap_or_else(Instant::now),
            cursor: Cursor::default(),
        });
        Ok(info)
    }

    fn info_of(job: &Job) -> JobReport {
        JobReport {
            elapsed: job.started.elapsed(),
            ..job.info.clone()
        }
    }

    /// The running job.
    #[must_use]
    pub fn running(&self) -> Option<JobReport> {
        let mut state = self.lock();
        Self::retire(&mut state);
        state.job.as_ref().map(Self::info_of)
    }

    /// The running job and its run, for a call that waits on it or stops it.
    #[must_use]
    pub fn current(&self) -> Option<(JobReport, ShellProcess)> {
        let mut state = self.lock();
        Self::retire(&mut state);
        state
            .job
            .as_ref()
            .map(|job| (Self::info_of(job), job.run.clone()))
    }

    /// Note that the model waits, in the run `run_id`, on the running job:
    /// the run is interested in it from now on ([`Self::note_interest`]).
    pub fn note_waited(&self, run_id: &str) {
        if let Some(job) = self.lock().job.as_mut() {
            job.info.waited = true;
            Self::add_interest(&mut job.info, run_id);
        }
    }

    /// Note that the run `run_id` took an interest in the running job (it
    /// sent the job's command again): it is told of the job's end, and its
    /// answer is held for the job, as the run that started it. The job stays
    /// the starter's: only a stop of that run ends it.
    pub fn note_interest(&self, run_id: &str) {
        if let Some(job) = self.lock().job.as_mut() {
            Self::add_interest(&mut job.info, run_id);
        }
    }

    fn add_interest(info: &mut JobReport, run_id: &str) {
        if info.run_id != run_id && !info.interested.iter().any(|run| run == run_id) {
            info.interested.push(run_id.to_string());
        }
    }

    /// What the running job wrote since the model last saw its output, and
    /// move the mark to the end of it.
    #[must_use]
    pub fn take_unseen_output(&self) -> Output {
        let mut state = self.lock();
        match state.job.as_mut() {
            Some(job) => job.run.output_since(&mut job.cursor),
            None => Output::default(),
        }
    }

    /// Where the model's view of the running job's output ends, without
    /// moving it ([`Self::take_unseen_output`] does): what a call that shows
    /// the output as it comes starts from, so a line the model has already
    /// been given is not shown again. What is shown is for the person only: a
    /// result clamps a large output to a head and a tail, and the lines it
    /// cuts were shown as they came.
    #[must_use]
    pub fn unseen_cursor(&self) -> Cursor {
        self.lock()
            .job
            .as_ref()
            .map(|job| job.cursor)
            .unwrap_or_default()
    }

    /// The job a `wait` or a `stop` made now is about: the running one, else
    /// the newest ended one whose result the model has not been given
    /// ([`Self::take_result`]'s pick, which is not taken here), with its id
    /// and command.
    #[must_use]
    pub fn subject(&self) -> Option<(u32, String)> {
        let mut state = self.lock();
        Self::retire(&mut state);
        if let Some(job) = &state.job {
            return Some((job.info.id, job.info.command.clone()));
        }
        let at = Self::result_pick(&state)?;
        let job = &state.finished[at];
        Some((job.id, job.command.clone()))
    }

    /// Where, among the ended jobs, the result a `wait` made now gives is:
    /// the newest whose result has not been given. A job the user's stop
    /// killed ([`Finished::stopped_with_turn`]) ends the search with nothing:
    /// it has no result, and an older job's is not what the model asks after
    /// (it could be a stale run of the same command).
    fn result_pick(state: &State) -> Option<usize> {
        for (at, job) in state.finished.iter().enumerate().rev() {
            if job.stopped_with_turn {
                return None;
            }
            if !job.taken {
                return Some(at);
            }
        }
        None
    }

    /// How many jobs have ended in the session. A rise is a change in the
    /// world: what a command looked at may have changed.
    #[must_use]
    pub fn ended(&self) -> u64 {
        let mut state = self.lock();
        Self::retire(&mut state);
        state.ended
    }

    /// The newest ended job whose result the model has not been given, and
    /// the result is now given: the job it asks after, when no job runs, is
    /// the last one it started, not one from earlier that it was told of. A
    /// job the user's stop killed has no result, and the search goes no
    /// further back past it ([`Self::result_pick`]). The running job, if any,
    /// is not touched.
    #[must_use]
    pub fn take_result(&self) -> Option<Finished> {
        let mut state = self.lock();
        Self::retire(&mut state);
        let at = Self::result_pick(&state)?;
        let job = &mut state.finished[at];
        job.taken = true;
        job.told = true;
        Some(job.clone())
    }

    /// The result of job `id`, which ended and whose result the model has not
    /// been given, and the result is now given. `None` when that job has not
    /// ended, or its result was given. No other job's result is touched.
    #[must_use]
    pub fn take_result_of(&self, id: u32) -> Option<Finished> {
        let mut state = self.lock();
        Self::retire(&mut state);
        let job = state
            .finished
            .iter_mut()
            .find(|job| job.id == id && !job.taken)?;
        job.taken = true;
        job.told = true;
        Some(job.clone())
    }

    /// The ended jobs the next request has not said so of, and said now, for
    /// a run that counts `runs` as its own: that run, and the runs of the
    /// unfinished turn it resumes. The jobs one of them started, or took an
    /// interest in ([`JobReport::interested`]), are its `own` news, and told to
    /// the model; the rest are `other` (a job an earlier turn's run started
    /// and nobody was told of): the run records them and tells the model
    /// nothing, for the model has not asked, and a run that began after the
    /// job did must not take it for its own work. A job whose result a
    /// `wait` gave the model is not news; one the model waited on that then
    /// ended while it did something else is, for no `wait` gave its end.
    /// Whether the model waited holds an answer for a running job (it chose
    /// to leave it) and decides no news.
    #[must_use]
    pub fn take_news(&self, runs: &[String]) -> News {
        let mut state = self.lock();
        Self::retire(&mut state);
        let mut news = News::default();
        for job in state
            .finished
            .iter_mut()
            .filter(|job| !job.told && !job.taken)
        {
            job.told = true;
            if job.concerns(runs) {
                news.own.push(job.clone());
            } else {
                news.other.push(job.clone());
            }
        }
        news
    }

    /// Whether there is news to say ([`Self::take_news`]) or a job the model
    /// has not waited on is running: a final answer is held for it, once.
    #[must_use]
    pub fn unattended(&self) -> bool {
        let mut state = self.lock();
        Self::retire(&mut state);
        state.job.as_ref().is_some_and(|job| !job.info.waited)
            || state.finished.iter().any(|job| !job.told && !job.taken)
    }

    /// The last job that ended, whatever was said of it.
    #[must_use]
    pub fn last_finished(&self) -> Option<Finished> {
        let mut state = self.lock();
        Self::retire(&mut state);
        state.finished.back().cloned()
    }

    /// Say the session runs one prompt, and the process ends with it.
    pub fn set_one_shot(&self) {
        self.one_shot.store(true, Ordering::Relaxed);
    }

    /// Whether the session runs one prompt ([`Self::set_one_shot`]).
    #[must_use]
    pub fn is_one_shot(&self) -> bool {
        self.one_shot.load(Ordering::Relaxed)
    }

    /// End the running job: killed, with its whole process group, and
    /// retired. `None` when none runs, or when it is still running after the
    /// kill (it is given a moment).
    pub async fn stop(&self) -> Option<Finished> {
        let (info, run) = self.current()?;
        let _ = run.kill().await;
        let mut state = self.lock();
        Self::retire(&mut state);
        let job = state.finished.iter_mut().find(|job| job.id == info.id)?;
        job.taken = true;
        job.told = true;
        Some(job.clone())
    }

    /// Say that the run `run_id` resumes an unfinished turn whose earlier
    /// runs are `earlier` (`Recovery::runs`): the run and those runs are one
    /// user turn, so a stop of the run ends what any of them started
    /// ([`Self::end_run`]). Only the latest run's turn is kept: a later call
    /// replaces it, and a run that resumes nothing never calls it.
    pub fn join_turn(&self, run_id: &str, earlier: &[String]) {
        self.lock().turn = Some((run_id.to_string(), earlier.to_vec()));
    }

    /// End the jobs the run `run_id` started, and those the runs of the
    /// unfinished turn it resumes started ([`Self::join_turn`]), for a run
    /// the user stopped: the stopped run and the failed run before it are one
    /// user turn, and everything behind a stopped turn stops. The running one
    /// is killed with its whole process group (a `SIGKILL`,
    /// not waited for: [`EndedWithRun::gone`] does), and its end is no news
    /// and no `wait` result ([`Finished::stopped_with_turn`]). The job is
    /// filed as ended at once, so it does not hold the board's one slot while
    /// its group goes down. A job of those runs that was already over is only
    /// marked told (no news will reopen it), and stays for `wait`. Another
    /// run's job is left running. Does not block, and is safe to call again:
    /// it returns the jobs it ended this time, and one already ended is not
    /// returned twice. A run that failed (not stopped) does not call it: its
    /// job stays for the next message to resume and `wait` on. A run whose
    /// turn the user's deny ended ([`Self::note_denied`]) ends nothing here
    /// either.
    ///
    /// What it does not reach, and the limits of "stop means stop":
    /// - Off Unix only the shell is killed and what it started survives
    ///   (there is no Job Object; see `process.rs`).
    /// - A process that left the process group (`setsid`, `setpgid`, GNU
    ///   `timeout`) is not in the signal's reach.
    /// - A run let go ([`ShellProcess::release`]: a build daemon a shell left, or an `&`
    ///   line refused as a second job) is on no board and is not ended.
    /// - A job a run outside the stopped run's turn started (an earlier,
    ///   completed turn's), that this run only waited on, belongs to that
    ///   turn and survives; so does a failed turn's job when the stopped run
    ///   does not resume that turn (a retry, or a turn whose recovery is
    ///   spent).
    /// - A lulu that is killed or crashes signals nothing: the group is left
    ///   running until it exits.
    pub fn end_run(&self, run_id: &str) -> Vec<EndedWithRun> {
        let mut state = self.lock();
        Self::retire(&mut state);
        if state.denied.as_deref() == Some(run_id) {
            return Vec::new();
        }
        let mut own = vec![run_id.to_string()];
        if let Some((_, earlier)) = state.turn.as_ref().filter(|(run, _)| run == run_id) {
            own.extend(earlier.iter().cloned());
        }
        let mut ended = Vec::new();
        if state
            .job
            .as_ref()
            .is_some_and(|job| own.contains(&job.info.run_id))
        {
            if let Some(job) = state.job.take() {
                // Killed, and filed as ended at once: the slot is free for
                // the next turn's job while the group is still going down.
                job.run.0.shared.kill();
                ended.push(EndedWithRun {
                    id: job.info.id,
                    command: job.info.command.clone(),
                    elapsed: job.started.elapsed(),
                    run: job.run.clone(),
                });
                Self::file(&mut state, job, None, true, true);
            }
        }
        // What ended on its own is not news to the run that is gone, but the
        // next message resumes this turn and may still `wait` for the result.
        for job in state
            .finished
            .iter_mut()
            .filter(|job| own.contains(&job.run_id))
        {
            job.told = true;
        }
        ended
    }

    /// Say that the user's deny of a call is what ended the run `run_id`'s
    /// turn, not a stop: the turn is left unfinished, as a failed one is, and
    /// the job it started stays for the next message to resume and `wait` on.
    /// [`Self::end_run`] of that run ends nothing.
    pub fn note_denied(&self, run_id: &str) {
        self.lock().denied = Some(run_id.to_string());
    }

    /// Kill the running job without waiting, for a session that is ending. A
    /// job that is over is retired first, and nothing is signalled for it.
    pub fn kill_now(&self) {
        let mut state = self.lock();
        Self::retire(&mut state);
        if let Some(job) = &state.job {
            job.run.0.shared.kill();
        }
    }
}

#[cfg(test)]
mod tests;
