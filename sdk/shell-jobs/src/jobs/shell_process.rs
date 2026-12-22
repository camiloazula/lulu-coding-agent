//! A run: the process a command spawned, its two streams kept as they come,
//! and the task that drives it to its end.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::{watch, Notify};

use super::STOP_GRACE;
use crate::process::{GroupWatch, ProcessGroup, MAX_STREAM_BYTES};
use crate::RecoverPoisonedLock;

/// How long the pipes of a shell that has exited are given to drain before
/// the run counts what is left of them as held by someone else.
const PIPE_GRACE: Duration = Duration::from_millis(400);

/// How often a run whose shell has exited looks at what it left running, for
/// the first [`FAST_POLL_FOR`] of it, and how often after that: a server
/// left running for an hour is looked at once a second, not ten times.
const GROUP_POLL: Duration = Duration::from_millis(100);
const SLOW_POLL: Duration = Duration::from_secs(1);
const FAST_POLL_FOR: Duration = Duration::from_secs(5);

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

pub(super) struct Shared {
    out: Mutex<Capture>,
    err: Mutex<Capture>,
    phase: watch::Sender<Phase>,
    kill: Notify,
    pub(super) killed: AtomicBool,
    /// [`ShellProcess::release`]: the process is let go, and nothing watches it.
    released: AtomicBool,
    release: Notify,
    pub(super) sink: Mutex<Option<Box<dyn Sink>>>,
    /// The run's own last word to its sink was said ([`Self::close_sink`]): no
    /// sink is shown anything after it. Written and read with `sink` locked,
    /// so a sink [`ShellProcess::attach`] installs is either finished by the close or
    /// told of it, and never left holding on to a run that has ended.
    closed: AtomicBool,
    pub(super) group: Option<ProcessGroup>,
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
    pub(super) fn close_sink(&self) {
        let mut slot = self.sink.lock().recover_poisoned();
        self.closed.store(true, Ordering::Relaxed);
        if let Some(mut sink) = slot.take() {
            sink.finish();
        }
    }

    /// Kill the process group. A run that is over kills nothing: its group
    /// id may be another process's by now.
    pub(super) fn kill(&self) {
        if matches!(*self.phase.borrow(), Phase::Done { .. }) {
            return;
        }
        self.killed.store(true, Ordering::Relaxed);
        if let Some(group) = &self.group {
            group.kill();
        }
        self.kill.notify_one();
    }
}

pub(super) struct Inner {
    pub(super) shared: Arc<Shared>,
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
pub struct ShellProcess(pub(super) Arc<Inner>);

impl ShellProcess {
    /// Keep `child` as a run. Its pipes are read as it runs, and `sink`, when
    /// there is one, sees the bytes as they come. `group` is the group the
    /// child was spawned in ([`crate::process::spawn_grouped`]), which a kill
    /// ends whole. Needs a tokio runtime.
    ///
    /// # Panics
    ///
    /// Never for a child with piped output, which the caller set.
    #[must_use]
    pub fn spawn(
        mut child: tokio::process::Child,
        group: Option<ProcessGroup>,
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
    // A killed shell reports no code. A signal gives none; Windows gives what
    // ended a process an exit code, so it is dropped here.
    #[cfg(windows)]
    let code = code.filter(|_| !shared.killed.load(Ordering::Relaxed));
    // What the shell wrote last is still in the pipes: they are given a
    // moment to drain, and one something else holds open is not waited for.
    let mut drained = tokio::time::timeout(PIPE_GRACE, &mut readers).await.is_ok();
    let mut watch = shared.group.as_ref().map(GroupWatch::new);
    let alive = |watch: &mut Option<GroupWatch>| watch.as_mut().is_some_and(GroupWatch::alive);
    // A Windows job may count a process (the shell's console host too) a
    // moment after it has ended: what is left is looked at again before it is
    // reported.
    #[cfg(windows)]
    if alive(&mut watch) {
        tokio::time::sleep(GROUP_POLL).await;
    }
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
                if let Some(group) = &shared.group {
                    group.kill();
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

#[cfg(test)]
mod tests;
