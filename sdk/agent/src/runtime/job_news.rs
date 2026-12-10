//! What the run says of the session's background job, which no tool call of
//! the model carries (`docs/design/tool-metadata.md`, "Jobs"): that a job
//! ended while the model looked elsewhere, that the model is about to answer
//! with one still running, and that a one-shot run ends with one. The job is
//! the session's ([`JobBoard`]); the run only reads it.

use std::fmt::Write as _;
use std::sync::Arc;

use capabilities_core::jobs::{Finished, JobBoard, JobInfo};
use model::Usage;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;

use super::Runner;

/// How many of its last lines a job that ended unreported is shown with.
const TAIL_LINES: usize = 20;

/// How a job ended, in a few words.
fn how(job: &Finished) -> String {
    if job.stopped {
        "was stopped".to_string()
    } else {
        match job.code {
            Some(code) => format!("exited with code {code}"),
            None => "was ended by a signal".to_string(),
        }
    }
}

/// What the model reads when jobs ended and it never waited on them: each
/// one's command, how it ended and the end of what it wrote.
pub(super) fn ended_text(jobs: &[Finished]) -> String {
    let mut text = String::new();
    for job in jobs {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        let _ = write!(
            text,
            "Job {} (`{}`) {} after {}s.",
            job.id,
            job.command,
            how(job),
            job.elapsed.as_secs()
        );
        let tail = job.tail(TAIL_LINES);
        if tail.is_empty() {
            text.push_str(" It wrote no output.");
        } else {
            let _ = write!(text, " The end of its output:\n{tail}");
        }
    }
    text
}

/// What the run logs of jobs that ended and the model is not told of: each
/// one's id, command and end, and none of what it wrote (a job's output is
/// the user's data; the trace has it when payloads are kept).
pub(in crate::runtime) fn ended_log(jobs: &[Finished]) -> String {
    jobs.iter()
        .map(|job| {
            format!(
                "Job {} (`{}`) {} after {}s; noted, the model is not told.",
                job.id,
                crate::runtime::truncate_job_command(&job.command),
                how(job),
                job.elapsed.as_secs()
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// What the model reads when it answers while a job it never waited on
/// still runs.
pub(super) fn running_text(job: &JobInfo) -> String {
    format!(
        "Job {} (`{}`) is still running and you have not waited on it. Call `wait` for its \
         result, or `stop` to end it, then answer. Your answer is not lost: give it again.",
        job.id, job.command
    )
}

/// What the run logs when a one-shot run ends with a job still running and
/// stops it.
pub(super) fn one_shot_end_text(job: &JobInfo) -> String {
    format!(
        "The run is over and job {} (`{}`) still ran after {}s: it was stopped.",
        job.id,
        job.command,
        job.elapsed.as_secs()
    )
}

impl<D, O> Runner<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    /// The session's job board, once it has had a job. A run with no
    /// capabilities has none.
    pub(super) fn job_board(
        &self,
        deps: &D,
        step: u32,
        usage: &Usage,
        run_id: &str,
    ) -> Option<Arc<JobBoard>> {
        let context = self.hook_ctx(deps, step, usage, run_id)?;
        JobBoard::existing(&context.session_state)
    }

    /// A one-shot run is over: the process ends with it, so a job still
    /// running is stopped now, with what it ran and how long, and the
    /// notice goes to the log and the trace. The model gave its answer
    /// already, and its one hold for the job (`handle_terminal_text`) too.
    pub(super) async fn end_one_shot_job(
        &self,
        deps: &D,
        state: &super::run_state::RunState,
        tx: &tokio::sync::mpsc::Sender<super::RunEvent<O>>,
    ) {
        let Some(board) = self.job_board(deps, state.iteration, &state.total_usage, &state.run_id)
        else {
            return;
        };
        if !board.is_one_shot() {
            return;
        }
        let Some(job) = board.running() else {
            return;
        };
        let text = one_shot_end_text(&job);
        tracing::warn!(run_id = %state.run_id, job = job.id, "{text}");
        board.stop().await;
        let _ = tx
            .send(super::RunEvent::Nudged {
                kind: crate::NudgeKind::JobStopped,
                text: Some(text),
                calls: Vec::new(),
            })
            .await;
    }

    /// Whether a job ended since `memory` last looked.
    pub(super) fn jobs_ended(
        &self,
        deps: &D,
        step: u32,
        usage: &Usage,
        run_id: &str,
        memory: &mut super::call_memory::CallMemory,
    ) -> bool {
        self.job_board(deps, step, usage, run_id)
            .is_some_and(|board| memory.jobs_ended(board.ended()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use capabilities_core::jobs::JobOrigin;
    use std::time::Duration;

    #[test]
    fn a_job_still_running_is_named_with_the_two_tools_that_answer_it() {
        let job = JobInfo {
            id: 3,
            command: "npm start".to_string(),
            origin: JobOrigin::Explicit,
            elapsed: Duration::from_secs(4),
            waited: false,
            run_id: "run-1".to_string(),
            interested: Vec::new(),
        };
        let text = running_text(&job);
        assert!(text.contains("Job 3 (`npm start`)"));
        assert!(text.contains("`wait`") && text.contains("`stop`"));
        assert!(one_shot_end_text(&job).contains("job 3"));
    }
}
