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

use crate::RecoverPoisonedLock;
use crate::SessionState;

mod job_report;
mod shell_process;

pub use job_report::{EndedWithRun, Finished, JobOrigin, JobReport, News};
pub use shell_process::{Cursor, Output, Phase, ShellProcess, Sink, Stream};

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

/// How long a stopped run is given to be seen as over.
const STOP_GRACE: Duration = Duration::from_secs(2);

/// Most finished jobs the board keeps for `wait` and the next request.
const KEPT_FINISHED: usize = 8;

struct Job {
    info: JobReport,
    run: ShellProcess,
    started: Instant,
    /// How much of its output the model has been shown.
    cursor: Cursor,
}

/// How a job that is filed ended.
enum JobEnding {
    /// On its own, or stopped by a call: `code` as the shell gave it.
    Own { code: Option<i32>, stopped: bool },
    /// With the run that owned it: never news, never a `wait`'s result.
    WithItsRun,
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
            Self::file(state, job, JobEnding::Own { code, stopped });
        }
    }

    /// Move `job`, which ended, to the ended ones. A job that ended with the
    /// run that owned it is filed stopped, with no code, and silent: never
    /// news and never a `wait` result, for nobody is left to be told.
    fn file(state: &mut State, job: Job, ending: JobEnding) {
        let (code, stopped, silent) = match ending {
            JobEnding::Own { code, stopped } => (code, stopped, false),
            JobEnding::WithItsRun => (None, true, true),
        };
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
                Self::file(&mut state, job, JobEnding::WithItsRun);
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
