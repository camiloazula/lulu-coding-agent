//! The `bash` tool implementation. Runs a shell command and returns the exit
//! code, the output (a test run's passing tests folded into counts, then
//! clamped head-and-tail when long). The schema and wiring live with the
//! `#[tool] bash` method in `capability.rs`.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use capabilities_core::jobs::{JobBoard, JobOrigin, JobReport};
use capabilities_core::sandbox::Refusal;
use capabilities_core::{CapabilityContext, ShellLine};

use crate::format::{clamp_chars_with_hint, MAX_EXCERPT_CHARS};
use crate::response::{BashData, ToolResponse};
use crate::state::{BashEnd, Inner, Left, Limits, Partial, SandboxError, STATE_OWNER};
use crate::test_output::fold_passing_tests;
use crate::tools::bash_guard;
use crate::tools::bash_notes::{self, FailedSearch};
use crate::tools::jobs;
use crate::tools::search_failure;
use crate::tools::shell_hint::{self, ShellHint};
use crate::tools::worktrees;

/// How a `bash` call is run: by the model, or for the user's own `!` shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BashCaller {
    /// The model's call. A command still running after the foreground budget
    /// carries on as the session's job; with `background` the budget is the
    /// short grace, so a fast command or a failure to start still comes back
    /// in the call.
    Model { background: bool },
    /// A command the user typed, or the app's own (a commit): run to its end
    /// in the foreground, killed at `timeout_secs`, never a job.
    Shell { timeout_secs: u32 },
}

/// The user's shell is held to the seconds it asks for, at least one and at
/// most the hard limit.
fn shell_limit(timeout_secs: u32) -> Duration {
    Duration::from_secs(u64::from(timeout_secs).clamp(1, crate::state::HARD_LIMIT_SECS))
}

pub(crate) async fn run_bash(
    inner: &Arc<Inner>,
    ctx: &CapabilityContext,
    command: String,
    mode: BashCaller,
) -> ToolResponse<BashData> {
    let timing = inner.timing();
    let limits = match mode {
        BashCaller::Model { background: true } => Limits {
            job_after: Some((timing.grace, JobOrigin::Explicit)),
            hard: timing.hard,
        },
        BashCaller::Model { background: false } => Limits {
            job_after: Some((timing.soft, JobOrigin::SoftLimit)),
            hard: timing.hard,
        },
        BashCaller::Shell { timeout_secs } => Limits {
            job_after: None,
            hard: shell_limit(timeout_secs),
        },
    };
    // `find … -exec cat {} \;` prints every file the find reaches, which is a
    // read the model cannot range or count. The model's call runs as the
    // `find` alone and says so: it lists the paths, and `read` takes the one
    // it needs. The user's own shell runs the line as written.
    let (command, exec_cat_cut) = match matches!(mode, BashCaller::Model { .. })
        .then(|| capabilities_core::shell_read::find_exec_cat(&command))
        .flatten()
    {
        Some(listing) => (listing, true),
        None => (command, false),
    };
    // The same command sent again while its job runs is that job: its status,
    // not a second run. The user's own shell is never redirected. A command
    // asked to run in the background while a job runs is not started: there
    // is one job, and the model is told which.
    if let Some(answer) = job_answer(ctx, mode, &command) {
        return cut_note(answer, exec_cat_cut);
    }
    // Where the line starts: the shell may end the command somewhere else.
    let started_in =
        capabilities_core::shell_cwd_now(ctx).or_else(|| inner.workspace.first().cloned());
    let (output, left, beside) = match inner.bash_with(ctx, &command, limits).await {
        Ok(BashEnd::Done { out, left, beside }) => (out, left, beside),
        Ok(BashEnd::Running { job, partial }) => {
            return cut_note(running(&job, &partial, timing.soft), exec_cat_cut)
        }
        Ok(BashEnd::TimedOut {
            limit,
            partial,
            beside,
        }) => {
            let own_shell = matches!(mode, BashCaller::Shell { .. });
            return cut_note(
                timed_out(&command, limit, &partial, beside.as_ref(), own_shell),
                exec_cat_cut,
            );
        }
        Err(SandboxError::SandboxUnavailable(refusal)) => {
            return sandbox_unavailable(&refusal, matches!(mode, BashCaller::Shell { .. }))
        }
        Err(error) => return ToolResponse::error("shell error", error.to_string()),
    };
    let raw = if output.stderr.is_empty() {
        output.stdout.clone()
    } else {
        format!("{}\n{STDERR_MARKER}\n{}", output.stdout, output.stderr)
    };
    let mut response = shape_result(&command, output.exit_code, &raw, output.sandbox.as_deref());
    let failed_search = add_notes(
        &mut response,
        &command,
        &output,
        started_in.as_deref(),
        &inner.workspace,
    );
    explain_failed_search(
        &mut response,
        failed_search,
        inner,
        ctx,
        &command,
        started_in.as_deref(),
    )
    .await;
    response = cut_note(response, exec_cat_cut);
    left_notes(&mut response, &left, beside.as_ref());
    hint_note(&mut response, inner, ctx, &command);
    worktrees_note(&mut response, inner, &command, started_in).await;
    response
}

/// The answer to a model's call while its job runs, before anything runs:
/// the job's status when the call is the job's own command, and a refusal
/// when it asks for a second job in the background.
fn job_answer(
    ctx: &CapabilityContext,
    mode: BashCaller,
    command: &str,
) -> Option<ToolResponse<BashData>> {
    if matches!(mode, BashCaller::Model { .. }) {
        if let Some(job) = JobBoard::of(&ctx.session.state).running() {
            if bash_guard::is_the_jobs(&job.command, command) {
                return Some(jobs::status_again(ctx, &job));
            }
            if matches!(mode, BashCaller::Model { background: true }) {
                return Some(background_refused(&job));
            }
        }
    }
    None
}

/// A search stage that failed, whose result does not say why: look at the
/// paths it names, and run that stage alone to hear it. Only then.
async fn explain_failed_search(
    response: &mut ToolResponse<BashData>,
    failed_search: Option<FailedSearch>,
    inner: &Arc<Inner>,
    ctx: &CapabilityContext,
    command: &str,
    started_in: Option<&Path>,
) {
    if let Some(failed) = failed_search.filter(|failed| !failed.explained) {
        if let Some(why) =
            search_failure::explain(inner, ctx, command, failed.stage(), started_in).await
        {
            failed.explain(response, &why);
        }
    }
}

/// What the command left running, and the job that kept it in the
/// foreground.
fn left_notes(response: &mut ToolResponse<BashData>, left: &Left, beside: Option<&JobReport>) {
    if let Some(data) = response.data.as_mut() {
        match left {
            Left::Nothing => {}
            Left::Job(job) => {
                data.job = Some(job.id);
                data.notes.push(format!(
                    "The command left a process running; it is job {}. `wait` for it, or `stop` it.",
                    job.id
                ));
            }
            Left::Untracked => data.notes.push(match beside {
                Some(job) => format!(
                    "The command left a process running that nothing tracks: job {} runs, and \
                     one job runs at a time. `wait` for job {} or `stop` it before starting \
                     another in the background.",
                    job.id, job.id
                ),
                None => "The command left a process running that nothing tracks: this shell \
                         runs a command to its end and has no jobs."
                    .to_string(),
            }),
            Left::Helper => data.notes.push(
                "The command left a process running that nothing tracks: it is not a job, since \
                 the line did not start it with `&`."
                    .to_string(),
            ),
        }
        // `Untracked` has said it, with the job it was refused for.
        if let Some(job) = beside.filter(|_| !matches!(left, Left::Untracked)) {
            data.notes.push(format!(
                "Job {} was running, so this command stayed in the foreground. `wait` for job {} \
                 or `stop` it before starting another in the background.",
                job.id, job.id
            ));
        }
    }
}

/// The hint is said once a turn, to the first command that only reads, and
/// not for a line a capped `read` asked the model to run.
fn hint_note(
    response: &mut ToolResponse<BashData>,
    inner: &Arc<Inner>,
    ctx: &CapabilityContext,
    command: &str,
) {
    if let Some(data) = response.data.as_mut() {
        data.inspection_hint = ctx
            .session
            .state
            .get_or_insert_with(STATE_OWNER, shell_hint::SLOT_NAME, ShellHint::default)
            .hint_for(&ctx.run.id, command, |word| {
                inner.resolve(Path::new(word)).display().to_string()
            });
    }
}

/// Other checkouts of the repository the line went through: said each time
/// it is so (`worktrees`). A line with none of the programs it reads is
/// left alone; the look otherwise is a few file reads, off the runtime.
async fn worktrees_note(
    response: &mut ToolResponse<BashData>,
    inner: &Arc<Inner>,
    command: &str,
    started_in: Option<std::path::PathBuf>,
) {
    if let (Some(data), Some(cwd)) = (response.data.as_mut(), started_in) {
        let line = ShellLine::parse(command);
        if worktrees::models(&line) {
            let command = command.to_owned();
            let workspace = inner.workspace.clone();
            data.nested_worktrees = tokio::task::spawn_blocking(move || {
                worktrees::shell_note(&line, &command, &cwd, &workspace)
            })
            .await
            .ok()
            .flatten();
        }
    }
}

/// What a `find … -exec cat` that ran as its listing says of itself.
const EXEC_CAT_NOTE: &str = "`-exec cat` was not run: these are the matching paths. Read the one \
                             you need with `read`.";

/// `response` with the note a `find … -exec cat` cut says of itself, when `cut`
/// is set, on whatever the call came to: its output, a job it started, a
/// timeout, the status of the job it already was.
fn cut_note(mut response: ToolResponse<BashData>, cut: bool) -> ToolResponse<BashData> {
    if cut {
        if let Some(data) = response.data.as_mut() {
            data.notes.push(EXEC_CAT_NOTE.to_string());
        }
    }
    response
}

/// The cautions a result carries beyond its exit code and output
/// ([`bash_notes`]): a pipeline whose earlier stage failed behind a last stage
/// that did not, an exit of 0 with a failure in stderr, a `head -N` that ended
/// the output of a pipeline, and a search that listed the `target/` build
/// folder. They go in `data.notes`; the pipeline failure is also in the
/// summary, which is what a model reads first, and a search stage that failed
/// (exit 2 or more) makes the call an error when the pipeline printed nothing
/// (after the banners of its `echo`s): its output is no list of matches. One
/// that printed matches before it failed gets a note instead.
///
/// A failed search says why when the result can ([`search_failure`]): its own
/// words, when its stderr is in the result, quoted as they are. Otherwise the
/// words say that its error output is not here, and the caller gets the
/// [`FailedSearch`] back to look further (the paths the stage names, the
/// stage run alone); stderr that was thrown away is never cited.
pub(crate) fn add_notes(
    response: &mut ToolResponse<BashData>,
    command: &str,
    output: &crate::state::BashOutput,
    started_in: Option<&Path>,
    workspace: &[std::path::PathBuf],
) -> Option<FailedSearch> {
    let data = response.data.as_mut()?;
    let mut failed_search = None;
    let searches = bash_notes::search_stages(command, output.pipe_status.len());
    if let Some(mut failure) = bash_notes::pipe_failure(&output.pipe_status, &searches) {
        data.pipe_status.clone_from(&failure.stages);
        // Only an exit of 0 hides it: a non-zero exit is already a failure.
        if output.exit_code == 0 {
            data.notes.push(failure.note());
            let first = first_meaningful_line(&data.output).unwrap_or_default();
            // Within the envelope's summary limit, whatever the line holds.
            let room = capabilities_core::MAX_SUMMARY_BYTES;
            let mut summary = format!("exit=0 ({})", failure.short());
            for ch in format!(": {first}").chars() {
                if summary.len() + ch.len_utf8() > room {
                    break;
                }
                summary.push(ch);
            }
            response.summary = summary;
            // A search that failed and printed nothing found nothing: the
            // call is an error, not an empty result. One that printed
            // matches before it failed showed them: a note says there may
            // be more.
            if let Some(&stage) = failure.failed_searches.first() {
                failure.unexplained = if search_failure::stage_discards_stderr(command, stage) {
                    bash_notes::Unexplained::Discarded
                } else if output.stderr.trim().is_empty()
                    && search_failure::own_error_line("grep", &output.stdout, "").is_none()
                {
                    bash_notes::Unexplained::NoErrorLine
                } else {
                    bash_notes::Unexplained::Untied
                };
                let printed = bash_notes::search_printed(command, stage, &output.stdout);
                // The call's stderr is one for every stage: its `grep:` line is
                // this stage's only when no other search could have said it.
                let why = search_failure::error_is_stage_s(command, stage, &output.pipe_status)
                    .then(|| search_failure::stage_of(command, stage))
                    .flatten()
                    .and_then(|stage| {
                        search_failure::from_output(&stage, &output.stdout, &output.stderr)
                    });
                if printed {
                    data.notes.extend(failure.partial_search_note(why.as_ref()));
                } else if let Some(error) = failure.search_error(why.as_ref()) {
                    response.code = capabilities_core::ToolCode::Error;
                    response.next = None;
                    response.error = Some(error);
                }
                failed_search = Some(FailedSearch {
                    failure,
                    printed,
                    explained: why.is_some(),
                });
            }
        }
    } else if output.exit_code == 0 {
        data.notes
            .extend(bash_notes::failed_with_exit_zero(&output.stderr));
    }
    let data = response.data.as_mut()?;
    data.notes
        .extend(bash_notes::head_cap_notes(command, &output.stdout));
    data.notes.extend(bash_notes::target_note(
        command,
        &output.stdout,
        started_in,
        workspace,
    ));
    failed_search
}

/// What a command that has not ended has written, as the model reads it:
/// stdout, then a `[stderr]` line and the stderr text when there is any,
/// clamped to the excerpt budget.
pub(crate) fn partial_data(partial: &Partial) -> BashData {
    let raw = if partial.stderr.is_empty() {
        partial.stdout.clone()
    } else {
        format!("{}\n{STDERR_MARKER}\n{}", partial.stdout, partial.stderr)
    };
    let (output, truncated) = clamp_output(&raw);
    BashData {
        exit: None,
        job: None,
        command: None,
        of_job: None,
        again: false,
        nested_worktrees: None,
        inspection_hint: None,
        pipe_status: Vec::new(),
        notes: Vec::new(),
        total_bytes: raw.len(),
        output,
        truncated,
        sandbox: None,
    }
}

/// How the summary of a command that has not ended opens its output: its
/// first line, when it has written one.
fn with_first_line(head: String, raw: &str) -> String {
    match first_meaningful_line(raw) {
        Some(line) => format!("{head}: {}", line.chars().take(120).collect::<String>()),
        None => head,
    }
}

/// The result of a command that is still running when its foreground budget
/// ends: it carries on as `job`, with what it has written so far. The notes
/// say what to do next, once.
pub(crate) fn running(
    job: &JobReport,
    partial: &Partial,
    soft: Duration,
) -> ToolResponse<BashData> {
    let mut data = partial_data(partial);
    data.job = Some(job.id);
    data.notes.push(format!(
        "Still running as job {}: it carries on in the background. `wait` blocks for up to {}s \
         and returns its output and its exit code when it ends; `stop` ends it.",
        job.id,
        soft.as_secs().max(1)
    ));
    let head = format!(
        "still running as job {} after {}s",
        job.id,
        job.elapsed.as_secs()
    );
    ToolResponse::ok(with_first_line(head, &data.output), data)
}

/// The result of a `bash` call that asked for the background while a job
/// runs: nothing was started, and the error names the job and the two tools
/// that end it.
fn background_refused(job: &JobReport) -> ToolResponse<BashData> {
    let shown: String = job.command.chars().take(TIMED_OUT_COMMAND_CHARS).collect();
    ToolResponse::error(
        format!("not started: job {} runs", job.id),
        format!(
            "Job {} (`{shown}`) is still running, and one job runs at a time, so this was not \
             started. `wait` for it or `stop` it, then run this with `background` true.",
            job.id
        ),
    )
}

/// The result of a command killed at the hard limit, which a job could not
/// take over (one already ran, or the user's own shell asked for the limit):
/// what it wrote before it was killed is kept, and the error says the one
/// thing to do next. `own_shell` is the user's `!` shell, which has no
/// `background` to be told of.
pub(crate) fn timed_out(
    command: &str,
    limit: Duration,
    partial: &Partial,
    beside: Option<&JobReport>,
    own_shell: bool,
) -> ToolResponse<BashData> {
    let secs = limit.as_secs().max(1);
    // The error is kept to 400 characters (`ToolResponse::error`), so the
    // command is clipped short and the remedy stays whole.
    let shown: String = command.chars().take(TIMED_OUT_COMMAND_CHARS).collect();
    let remedy = match beside {
        _ if own_shell => {
            "Narrow it (one crate at a time), or run it in a terminal of your own.".to_string()
        }
        Some(job) => format!(
            "Job {} runs: `wait` for it or `stop` it, then run this with `background` true, \
             then `wait`.",
            job.id
        ),
        None => "Run it with `background` true, then `wait`; or narrow it (one crate at a \
                 time)."
            .to_string(),
    };
    let mut data = partial_data(partial);
    data.sandbox = None;
    data.notes
        .push("Killed; `output` is what it wrote before that.".to_string());
    ToolResponse::error_with_data(
        format!("killed at the {secs}s limit"),
        format!("command killed at the {secs}s limit, with all it started: {shown}. {remedy}"),
        data,
    )
}

/// The result of a command the sandbox could not be applied to: it did not
/// run (fail-safe, `docs/design/sandbox.md`). The model reads this, not the
/// user, so it names what the model can still do and nothing it cannot: a
/// weak model told about `/sandbox off` typed it as a shell line until the
/// loop guard ended the turn. Turning the sandbox off, or running an
/// installed lulu, is the user's: `refusal.fix` names those for the person
/// (`/status`, the Security page, the session's opening notice), and
/// `summary` and `error` are both model-visible, so neither carries it. The
/// reason is fitted so the closing words are never the part the envelope
/// cuts.
///
/// The user's own shell (`own_shell`, the app's review-pane run) is read only
/// by a person, who gets the fix where the model gets its instructions.
pub(crate) fn sandbox_unavailable(refusal: &Refusal, own_shell: bool) -> ToolResponse<BashData> {
    // History keeps a failure without data to this many characters of its
    // summary (`events.jsonl`), so the whole line fits it.
    const SUMMARY_LIMIT: usize = 180;
    let head = "denied: the sandbox could not be applied (";
    let summary_tail = "), so no command can run";
    let brief = fitted(
        &refusal.brief,
        SUMMARY_LIMIT - head.len() - summary_tail.len(),
    );
    let tail = match (&refusal.fix, own_shell) {
        (Some(fix), true) => format!("), so no command can run. {fix}"),
        (None, true) => "), so no command can run.".to_string(),
        (_, false) => "), so no command can run in this session. Do not call `bash` again. \
                       `read`, `text_search`, `edit` and `write` still work. If the task needs a \
                       command, say so in your answer."
            .to_string(),
    };
    let why = fitted(
        &refusal.why,
        capabilities_core::MAX_ERROR_BYTES.saturating_sub(head.len() + tail.len()),
    );
    ToolResponse::error(
        format!("{head}{brief}{summary_tail}"),
        format!("{head}{why}{tail}"),
    )
}

/// `text` cut to at most `max` bytes at a character boundary, with `…` where
/// it was cut.
fn fitted(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut cut = max.saturating_sub('…'.len_utf8());
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &text[..cut])
}

/// How much of a timed-out command its error message repeats.
const TIMED_OUT_COMMAND_CHARS: usize = 120;

/// The line that separates a command's stderr from its stdout in the raw text.
pub(crate) const STDERR_MARKER: &str = "[stderr]";

/// The model-facing result of a command that ran: the exit code, the output
/// (test runs folded, then clamped), and the hint. A
/// clamped output is `truncated` when the command succeeded; a command that
/// exited non-zero is an `error` that still carries its output.
pub(crate) fn shape_result(
    command: &str,
    exit_code: i32,
    raw: &str,
    sandbox: Option<&str>,
) -> ToolResponse<BashData> {
    let combined = fold_tests(command, exit_code, raw).unwrap_or_else(|| raw.to_string());
    let (clamped, truncated) = clamp_output(&combined);
    let summary = match first_meaningful_line(&combined) {
        Some(line) => format!(
            "exit={exit_code}: {}",
            line.chars().take(160).collect::<String>()
        ),
        None => format!("exit={exit_code}"),
    };
    let data = BashData {
        exit: Some(exit_code),
        job: None,
        command: None,
        of_job: None,
        again: false,
        output: clamped,
        truncated,
        total_bytes: combined.len(),
        // Set by the call, which knows where the line started (`worktrees`).
        nested_worktrees: None,
        // Set by the call, which knows the turn (`shell_hint`).
        inspection_hint: None,
        // A refusal the model would retry as it is: the same field, the same
        // words, each time (a structural guard, not a prompt rule).
        pipe_status: Vec::new(),
        notes: Vec::new(),
        sandbox: sandbox
            .filter(|words| {
                // The words say whether the network was on.
                let network = !words.contains("may not use the network");
                exit_code != 0 && crate::sandbox::refused_by_sandbox(raw, network)
            })
            .map(str::to_string),
    };
    if exit_code != 0 {
        ToolResponse::error_with_data(
            summary,
            format!("command exited with code {exit_code}"),
            data,
        )
    } else if truncated {
        ToolResponse::truncated(
            summary,
            data,
            "The middle of the output was left out, and this result cannot give it back. If \
             the command only reads or builds, so that running it twice changes nothing, run it \
             again with its output in a file (`<command> > out.log 2>&1`) and `read` that file \
             by line range (by its full path after a `cd`), or narrowed (`<command> 2>&1 | \
             grep <word>`). If it changed \
             something (a commit, a request, a migration), do not run it again.",
        )
    } else {
        ToolResponse::ok(summary, data)
    }
}

/// The first line of the output with content, skipping blank lines and the
/// stderr marker: a command that wrote only to stderr starts its raw text
/// with `[stderr]`, which says nothing about what failed.
fn first_meaningful_line(combined: &str) -> Option<&str> {
    combined
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && *line != STDERR_MARKER)
}

/// Fold a test run's passing tests into counts (see [`crate::test_output`])
/// and log how many were folded. `None` leaves the output as it is.
fn fold_tests(command: &str, exit_code: i32, output: &str) -> Option<String> {
    let folded = fold_passing_tests(command, exit_code, output)?;
    tracing::info!(
        passing_tests = folded.passing,
        exit = exit_code,
        "folded passing tests in bash output"
    );
    Some(folded.text)
}

/// Clamp the combined output to the excerpt budget, keeping its head and tail.
/// Returns the text and whether a middle section was omitted.
pub(crate) fn clamp_output(combined: &str) -> (String, bool) {
    let truncated = combined.chars().count() > MAX_EXCERPT_CHARS;
    let clamped = clamp_chars_with_hint(
        combined,
        "re-run through `head`, `tail`, or `grep` to narrow it, or use `read` for a file",
    );
    (clamped, truncated)
}

#[cfg(test)]
mod tests;
