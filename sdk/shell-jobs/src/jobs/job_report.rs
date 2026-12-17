//! What the board says of a job, running and ended, and how it became one.

use std::time::Duration;

use super::{Output, ShellProcess, CWD_MARKER, PIPE_MARKER, STOP_GRACE};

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
    pub(super) run: ShellProcess,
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
    pub(super) run: ShellProcess,
    /// Its result has been given to the model, whole.
    pub(super) taken: bool,
    /// The next request has said that it ended.
    pub(super) told: bool,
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
