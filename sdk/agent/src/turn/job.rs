//! Which `bash` step started a background job, and which `wait` and `stop`
//! steps are about it (`docs/design/tool-metadata.md`, "What a wait and a stop
//! show"). A `wait` takes no arguments, so a step that read only its call
//! could say nothing of the command it waits for: this is derived once, here,
//! from the steps the conversation holds, and every frontend draws what it
//! says.
//!
//! The ties are read from results. A `bash` result that started, adopted or
//! re-met a job has `data.job`; a `wait` or a `stop` result has `data.of_job`
//! (display only: the model never reads it) and `data.command`. A step that
//! has no result yet, or a record made before `of_job`, is the nearest earlier
//! job's: the session runs one job at a time, so it is the one.

use std::collections::HashMap;

use capabilities_core::{job_label, ToolIdentity};
use model::ToolLabel;
use serde_json::Value;

use super::trace::CallRef;
use super::Block;

/// What step number `at` of `steps`, a `wait` or a `stop`, says of its job,
/// for a frontend that holds the conversation's steps as a list
/// ([`super::detail::steps`]) and names them by place: the same tie as
/// [`links`]. Nothing for any other step, and the steps are not read for one.
#[must_use]
pub fn about_at(steps: &[&Block], at: usize) -> Option<JobLink> {
    let Block::ToolCall { name, .. } = steps.get(at)? else {
        return None;
    };
    if !matches!(
        ToolIdentity::parse(name),
        Some(ToolIdentity::Wait | ToolIdentity::Stop)
    ) {
        return None;
    }
    let named = |place: usize| CallRef::new(0, place.to_string());
    links(
        steps
            .iter()
            .enumerate()
            .map(|(place, block)| (named(place), *block)),
    )
    .by_call
    .remove(&named(at))
}

/// What a step says of the background job it belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobLink {
    /// A `bash` step that started the job (or met it again): the job's
    /// number and the `wait` and `stop` steps about it, in order.
    Started { job: u32, waited_by: Vec<CallRef> },
    /// A `wait` or a `stop` step: the command of the job it is about, in
    /// full, when known, and the `bash` step that started it, when it is in
    /// the conversation.
    About {
        command: Option<String>,
        started_by: Option<CallRef>,
    },
}

/// The [`JobLink`] of each step of a conversation that has one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JobLinks {
    by_call: HashMap<CallRef, JobLink>,
}

impl JobLinks {
    /// What `call` says of its job; nothing for a step that is not about one.
    #[must_use]
    pub fn of(&self, call: &CallRef) -> Option<&JobLink> {
        self.by_call.get(call)
    }

    /// Whether no step is about a job.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_call.is_empty()
    }
}

/// One job as the steps show it: the `bash` steps that carry it, and the
/// ones that wait on it.
struct JobSteps {
    job: u32,
    /// The command line, as the first step that carried the job sent it.
    command: String,
    /// The `bash` steps that started the job, then the ones that sent its
    /// command again (`data.again`).
    runs: Vec<CallRef>,
    waited_by: Vec<CallRef>,
    /// A `wait` or `stop` result said it ended.
    ended: bool,
}

/// The ties among `steps`, which are every step of the conversation in the
/// order they ran, each by its [`CallRef`] ([`super::trace::steps_of`]).
#[must_use]
pub fn links<'a>(steps: impl IntoIterator<Item = (CallRef, &'a Block)>) -> JobLinks {
    let mut groups: Vec<JobSteps> = Vec::new();
    // The `wait` and `stop` steps, by the group they were put in.
    let mut abouts: Vec<(CallRef, usize, Option<String>)> = Vec::new();
    for (call, block) in steps {
        let Block::ToolCall {
            name, args, result, ..
        } = block
        else {
            continue;
        };
        match ToolIdentity::parse(name) {
            Some(ToolIdentity::Bash) => {
                let Some((job, again)) = result.as_deref().and_then(started) else {
                    continue;
                };
                let command = args
                    .get("command")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                // A result that says it is the status of the job's command
                // sent again (`data.again`) is no second start: it belongs to
                // the job that runs. Anything else with a job is a start,
                // even of a command that ran before under the same number:
                // a resumed session counts its jobs from 1 again.
                let repeated = again
                    .then(|| groups.iter().rposition(|group| group.job == job))
                    .flatten();
                match repeated {
                    Some(at) => groups[at].runs.push(call),
                    None => groups.push(JobSteps {
                        job,
                        command,
                        runs: vec![call],
                        waited_by: Vec::new(),
                        ended: false,
                    }),
                }
            }
            Some(ToolIdentity::Wait | ToolIdentity::Stop) => {
                let settled = result.as_deref().map(JobSettled::of);
                // A result with no job in it (an error: there was no job)
                // is about nothing.
                if matches!(settled, Some(JobSettled::NoJob)) {
                    abouts.push((call, usize::MAX, None));
                    continue;
                }
                let named = settled.as_ref().and_then(JobSettled::job);
                let at = match named {
                    Some(job) => groups.iter().rposition(|group| group.job == job),
                    None => groups
                        .iter()
                        .rposition(|group| !group.ended)
                        .or(groups.len().checked_sub(1)),
                };
                let command = settled.as_ref().and_then(|settled| match settled {
                    JobSettled::Result { command, .. } => command.clone(),
                    JobSettled::NoJob => None,
                });
                if let Some(at) = at {
                    groups[at].waited_by.push(call.clone());
                    if matches!(settled, Some(JobSettled::Result { running: false, .. })) {
                        groups[at].ended = true;
                    }
                }
                abouts.push((call, at.unwrap_or(usize::MAX), command));
            }
            _ => {}
        }
    }
    let mut by_call = HashMap::new();
    for (call, at, command) in abouts {
        let group = groups.get(at);
        by_call.insert(
            call,
            JobLink::About {
                // The command the run sent, whole: a result keeps only the
                // head of a long one, so it speaks only when no run is linked.
                command: group.map(|group| group.command.clone()).or(command),
                started_by: group.and_then(|group| group.runs.first().cloned()),
            },
        );
    }
    for group in &groups {
        for run in &group.runs {
            by_call.insert(
                run.clone(),
                JobLink::Started {
                    job: group.job,
                    waited_by: group.waited_by.clone(),
                },
            );
        }
    }
    JobLinks { by_call }
}

/// What the result of a `wait` or a `stop` says of its job.
enum JobSettled {
    /// No job: an error with no data.
    NoJob,
    Result {
        /// The job's number: `of_job`, else the `job` of a result that was
        /// made before it, which only a job still running has.
        job: Option<u32>,
        command: Option<String>,
        /// The job still runs.
        running: bool,
    },
}

impl JobSettled {
    fn of(raw: &str) -> Self {
        let Some(data) = serde_json::from_str::<Value>(raw)
            .ok()
            .and_then(|parsed| parsed.get("data").cloned())
            .filter(Value::is_object)
        else {
            return Self::NoJob;
        };
        let count = |key: &str| {
            data.get(key)
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
        };
        Self::Result {
            job: count("of_job").or_else(|| count("job")),
            command: data
                .get("command")
                .and_then(Value::as_str)
                .map(str::to_string),
            running: count("job").is_some(),
        }
    }

    fn job(&self) -> Option<u32> {
        match self {
            Self::NoJob => None,
            Self::Result { job, .. } => *job,
        }
    }
}

/// The job a `bash` result carries (`data.job`) and whether the result is
/// that job's status for its command sent again (`data.again`), without
/// reading the rest of a large result when it cannot have a job.
fn started(raw: &str) -> Option<(u32, bool)> {
    if !raw.contains("\"job\"") {
        return None;
    }
    let parsed = serde_json::from_str::<Value>(raw).ok()?;
    let data = parsed.get("data")?;
    let job = data
        .get("job")?
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())?;
    let again = data.get("again").and_then(Value::as_bool).unwrap_or(false);
    Some((job, again))
}

/// The label of a `wait` or a `stop` step once its result says which job it
/// was about: the command, as the label a live call is given
/// (`capabilities_core::job_label`) names it. For a record made before the
/// label named the job, and a run that had no board to ask. Nothing changes
/// for another tool, or a result with no command.
pub fn settle_label(name: &str, label: &mut ToolLabel, result: &str) {
    let Some(identity) = ToolIdentity::parse(name)
        .filter(|identity| matches!(identity, ToolIdentity::Wait | ToolIdentity::Stop))
    else {
        return;
    };
    if let JobSettled::Result {
        command: Some(command),
        ..
    } = JobSettled::of(result)
    {
        *label = job_label(identity, &command);
    }
}
