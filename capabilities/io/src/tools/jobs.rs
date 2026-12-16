//! `wait` and `stop`: the model's two hands on the session's one job (the
//! command a `bash` call left running past its foreground budget, started with
//! `background`, or left behind by its shell: `capabilities_core::jobs`), and
//! the results a job gives.
//!
//! Both act only on the session's own job, and neither changes a file: `wait`
//! reads, and `stop` ends a process the model started. A job that ends moves
//! nothing of the shell's: the working directory the wrapper reports at its
//! end is dropped, not followed.

use std::sync::Arc;
use std::time::Duration;

use capabilities_core::jobs::{Finished, JobBoard, JobReport, Output, Phase, ShellProcess};
use capabilities_core::{CapabilityContext, MAX_SUMMARY_BYTES};

use crate::response::{BashData, ToolResponse};
use crate::state::progress::ProgressSink;
use crate::state::{
    parse_trailer, BashOutput, Inner, JobSandbox, Partial, JOB_SANDBOX_SLOT, STATE_OWNER,
};
use crate::tools::bash;

/// A `wait`'s hold on the job's output: while it lives, the lines the job
/// writes are reported to the call as they come (`ToolProgress`), from where
/// the model's view of its output ends, so a line the model was given before
/// is not shown again. What is shown is display only: the result clamps a
/// large output to a head and a tail, and a line it cuts was shown here all
/// the same. Dropped with the call, whether it returned or was cancelled, it
/// lets go, and the run keeps writing to its own record.
struct Attached<'a>(&'a ShellProcess);

impl<'a> Attached<'a> {
    fn new(run: &'a ShellProcess, board: &JobBoard, ctx: &CapabilityContext) -> Option<Self> {
        let progress = ctx.call.progress.clone()?;
        run.attach(Box::new(ProgressSink::new(progress)), board.unseen_cursor());
        Some(Self(run))
    }
}

impl Drop for Attached<'_> {
    fn drop(&mut self) {
        self.0.detach();
    }
}

/// A summary cut to the envelope's limit, on a character boundary.
fn fit(summary: String) -> String {
    if summary.len() <= MAX_SUMMARY_BYTES {
        return summary;
    }
    let mut cut = MAX_SUMMARY_BYTES;
    while !summary.is_char_boundary(cut) {
        cut -= 1;
    }
    summary[..cut].to_string()
}

/// What a job's streams hold, as a partial result: the wrapper's lines out.
fn partial_of(output: &Output) -> Partial {
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    Partial {
        stdout: parse_trailer(&stdout).stdout,
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

/// The result for a job that still runs: what it wrote since the model last
/// saw its output, and what to do next. `waited` is how long the call that
/// returns this blocked, when it did.
fn still_running(
    job: &JobReport,
    output: &Output,
    waited: Option<Duration>,
    note: String,
) -> ToolResponse<BashData> {
    let partial = partial_of(output);
    let mut data = bash::partial_data(&partial);
    data.job = Some(job.id);
    data.notes.push(note);
    let mut head = format!(
        "still running as job {} after {}s",
        job.id,
        job.elapsed.as_secs()
    );
    if let Some(waited) = waited {
        head = format!("{head} (waited {}s)", waited.as_secs());
    }
    let summary = if data.output.trim().is_empty() {
        format!("{head}, no new output")
    } else {
        let first = data
            .output
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or_default();
        format!("{head}: {}", first.chars().take(120).collect::<String>())
    };
    ToolResponse::ok(fit(summary), data)
}

/// A command sent again while its own job runs: the job's status, and it was
/// not started a second time.
pub(crate) fn status_again(ctx: &CapabilityContext, job: &JobReport) -> ToolResponse<BashData> {
    let board = JobBoard::of(&ctx.session.state);
    // The run that asks after the job is told when it ends, whoever started it.
    board.note_interest(&ctx.run.id);
    let output = board.take_unseen_output();
    let mut response = still_running(
        job,
        &output,
        None,
        format!(
            "Not started again: this is job {}'s command, which still runs. `wait` for it, or \
             `stop` it.",
            job.id
        ),
    );
    if let Some(data) = response.data.as_mut() {
        data.again = true;
    }
    response
}

/// The result for a job that ended. One that ran to its end reads as the
/// `bash` result of its command would have (`exit`, the output, the notes),
/// led by its job; one that was stopped says so and gives what it wrote.
fn finished(inner: &Arc<Inner>, ctx: &CapabilityContext, job: &Finished) -> ToolResponse<BashData> {
    let output = job.output();
    let stdout_raw = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let trailer = parse_trailer(&stdout_raw);
    let secs = job.elapsed.as_secs();
    if job.stopped {
        let partial = Partial {
            stdout: trailer.stdout,
            stderr,
        };
        let mut data = bash::partial_data(&partial);
        data.command = Some(job.command.clone());
        data.of_job = Some(job.id);
        data.notes.push(
            "Stopped: the job and the processes in its group were killed. One that started a \
             group of its own (`setsid`, GNU `timeout`) may still run."
                .to_string(),
        );
        return ToolResponse::ok(format!("stopped job {} after {secs}s", job.id), data);
    }
    let exit_code = job.code.unwrap_or(-1);
    let sandbox = ctx
        .session
        .state
        .get::<JobSandbox>(STATE_OWNER, JOB_SANDBOX_SLOT)
        .and_then(|words| words.of(job.id));
    let bash_output = BashOutput {
        exit_code,
        stdout: trailer.stdout,
        stderr,
        pipe_status: trailer.pipe_status,
        sandbox,
    };
    let raw = if bash_output.stderr.is_empty() {
        bash_output.stdout.clone()
    } else {
        format!(
            "{}\n{}\n{}",
            bash_output.stdout,
            bash::STDERR_MARKER,
            bash_output.stderr
        )
    };
    let mut response = bash::shape_result(
        &job.command,
        exit_code,
        &raw,
        bash_output.sandbox.as_deref(),
    );
    bash::add_notes(
        &mut response,
        &job.command,
        &bash_output,
        None,
        &inner.workspace,
    );
    if let Some(data) = response.data.as_mut() {
        data.command = Some(job.command.clone());
        data.of_job = Some(job.id);
    }
    response.summary = fit(format!(
        "job {} ended after {secs}s, {}",
        job.id, response.summary
    ));
    response
}

/// `wait`: block on the running job for up to the foreground budget. When it
/// ends, its result; at the cap, what it has written since, and that it still
/// runs. With no job running, the result of one that ended and has not been
/// given yet.
pub(crate) async fn run_wait(
    inner: &Arc<Inner>,
    ctx: &CapabilityContext,
) -> ToolResponse<BashData> {
    let board = JobBoard::of(&ctx.session.state);
    let wait_limit = inner.timing().soft;
    if let Some((job, run)) = board.current() {
        board.note_waited(&ctx.run.id);
        let began = std::time::Instant::now();
        let attached = Attached::new(&run, &board, ctx);
        let phase = run.finished(wait_limit).await;
        // The lines it wrote while this call waited are reported by now.
        drop(attached);
        // The result of the job waited on, not the oldest one nobody has been
        // given: another job that ended unwaited keeps its own.
        if matches!(phase, Phase::Done { .. }) {
            // It ended, so it does not "still run": when its result is gone
            // (given to a call that raced this one), there is no job to say.
            return match board.take_result_of(job.id) {
                Some(ended) => finished(inner, ctx, &ended),
                None => no_job(&board),
            };
        }
        let output = board.take_unseen_output();
        let job = board.running().unwrap_or(job);
        let mut response = still_running(
            &job,
            &output,
            Some(began.elapsed()),
            format!(
                "Still running after {}s of waiting. `wait` again, or `stop` it if it should \
                 not run this long.",
                wait_limit.as_secs().max(1)
            ),
        );
        if let Some(data) = response.data.as_mut() {
            data.command = Some(job.command);
            data.of_job = Some(job.id);
        }
        return response;
    }
    match board.take_result() {
        Some(ended) => finished(inner, ctx, &ended),
        None => no_job(&board),
    }
}

/// `stop`: end the running job, with everything it started, and give what it
/// wrote. A job that has already ended gives its result instead.
pub(crate) async fn run_stop(
    inner: &Arc<Inner>,
    ctx: &CapabilityContext,
) -> ToolResponse<BashData> {
    let board = JobBoard::of(&ctx.session.state);
    if board.running().is_some() {
        match board.stop().await {
            Some(ended) => return finished(inner, ctx, &ended),
            // It ended on its own as it was stopped: its result is the one
            // to give. Only a job still running after the kill is a failure.
            None if board.running().is_some() => {
                return ToolResponse::error(
                    "the job did not stop",
                    "The job is still running after the kill. `wait` for it.",
                );
            }
            None => {}
        }
    }
    match board.take_result() {
        Some(ended) => finished(inner, ctx, &ended),
        None => no_job(&board),
    }
}

/// The answer when there is no job to wait for or stop.
fn no_job(board: &JobBoard) -> ToolResponse<BashData> {
    let said = match board.last_finished() {
        // The stop killed it with no one told: it has no result, and the
        // model must not wait for one.
        Some(last) if last.stopped_with_turn => format!(
            " Job {} ended when the user stopped the turn: the stop killed it, so it has no \
             result. Do not wait for it.",
            last.id
        ),
        Some(last) => format!(" Job {} already ended and its result was given.", last.id),
        None => String::new(),
    };
    ToolResponse::error(
        "no job is running",
        format!("No background job is running.{said} Start one with `bash` and `background` true."),
    )
}

#[cfg(test)]
mod tests;
