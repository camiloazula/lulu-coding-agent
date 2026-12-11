//! The `bash` tool implementation. Runs a shell command and returns the exit
//! code, the output (a test run's passing tests folded into counts, then
//! clamped head-and-tail when long). The schema and wiring live with the
//! `#[tool] bash` method in `lib.rs`.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use capabilities_core::jobs::{JobBoard, JobInfo, JobOrigin};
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
pub(crate) enum Mode {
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

#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) async fn run_bash(
    inner: &Arc<Inner>,
    ctx: &CapabilityContext,
    command: String,
    mode: Mode,
) -> ToolResponse<BashData> {
    let timing = inner.timing();
    let limits = match mode {
        Mode::Model { background: true } => Limits {
            job_after: Some((timing.grace, JobOrigin::Explicit)),
            hard: timing.hard,
        },
        Mode::Model { background: false } => Limits {
            job_after: Some((timing.soft, JobOrigin::SoftLimit)),
            hard: timing.hard,
        },
        Mode::Shell { timeout_secs } => Limits {
            job_after: None,
            hard: shell_limit(timeout_secs),
        },
    };
    // `find … -exec cat {} \;` prints every file the find reaches, which is a
    // read the model cannot range or count. The model's call runs as the
    // `find` alone and says so: it lists the paths, and `read` takes the one
    // it needs. The user's own shell runs the line as written.
    let (command, exec_cat_cut) = match matches!(mode, Mode::Model { .. })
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
    if matches!(mode, Mode::Model { .. }) {
        if let Some(job) = JobBoard::of(&ctx.session_state).running() {
            if bash_guard::is_the_jobs(&job.command, &command) {
                return cut_note(jobs::status_again(ctx, &job), exec_cat_cut);
            }
            if matches!(mode, Mode::Model { background: true }) {
                return cut_note(background_refused(&job), exec_cat_cut);
            }
        }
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
            let own_shell = matches!(mode, Mode::Shell { .. });
            return cut_note(
                timed_out(&command, limit, &partial, beside.as_ref(), own_shell),
                exec_cat_cut,
            );
        }
        Err(SandboxError::SandboxUnavailable(refusal)) => {
            return sandbox_unavailable(&refusal, matches!(mode, Mode::Shell { .. }))
        }
        Err(e) => return ToolResponse::error("shell error", e.to_string()),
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
    // A search stage that failed, whose result does not say why: look at the
    // paths it names, and run that stage alone to hear it. Only then.
    if let Some(failed) = failed_search.filter(|failed| !failed.explained) {
        if let Some(why) =
            search_failure::explain(inner, ctx, &command, failed.stage(), started_in.as_deref())
                .await
        {
            failed.explain(&mut response, &why);
        }
    }
    response = cut_note(response, exec_cat_cut);
    if let Some(data) = response.data.as_mut() {
        match &left {
            Left::Nothing => {}
            Left::Job(job) => {
                data.job = Some(job.id);
                data.notes.push(format!(
                    "The command left a process running; it is job {}. `wait` for it, or `stop` it.",
                    job.id
                ));
            }
            Left::Untracked => data.notes.push(match &beside {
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
        if let Some(job) = beside.as_ref().filter(|_| !matches!(left, Left::Untracked)) {
            data.notes.push(format!(
                "Job {} was running, so this command stayed in the foreground. `wait` for job {} \
                 or `stop` it before starting another in the background.",
                job.id, job.id
            ));
        }
    }
    // The hint is said once a turn, to the first command that only reads, and
    // not for a line a capped `read` asked the model to run.
    if let Some(data) = response.data.as_mut() {
        data.inspection_hint = ctx
            .session_state
            .get_or_insert_with(STATE_OWNER, shell_hint::SLOT_NAME, ShellHint::default)
            .hint_for(&ctx.run_id, &command, |word| {
                inner.resolve(Path::new(word)).display().to_string()
            });
    }
    // Other checkouts of the repository the line went through: said each time
    // it is so (`worktrees`). A line with none of the programs it reads is
    // left alone; the look otherwise is a few file reads, off the runtime.
    if let (Some(data), Some(cwd)) = (response.data.as_mut(), started_in) {
        let line = ShellLine::parse(&command);
        if worktrees::models(&line) {
            let command = command.clone();
            let workspace = inner.workspace.clone();
            data.nested_worktrees = tokio::task::spawn_blocking(move || {
                worktrees::shell_note(&line, &command, &cwd, &workspace)
            })
            .await
            .ok()
            .flatten();
        }
    }
    response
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
pub(crate) fn running(job: &JobInfo, partial: &Partial, soft: Duration) -> ToolResponse<BashData> {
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
fn background_refused(job: &JobInfo) -> ToolResponse<BashData> {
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
    beside: Option<&JobInfo>,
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
/// loop guard ended the turn (#761). Turning the sandbox off, or running an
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
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use std::collections::BTreeMap;
    use std::fmt::Debug;
    use std::sync::{Mutex, PoisonError};

    use capabilities_core::ToolCode;
    use tracing::field::{Field, Visit};
    use tracing_subscriber::layer::{Context, SubscriberExt};
    use tracing_subscriber::Layer;

    use super::*;

    #[test]
    fn a_clamped_successful_command_is_truncated_not_ok() {
        // One meaning of `truncated` (see `ToolCode`): a call that worked but
        // whose output was capped. The flag in `data` agrees with the code.
        let big = "row of output\n".repeat(3_000);
        let out = shape_result("seq 1 6000", 0, &big, None);
        assert_eq!(out.code, ToolCode::Truncated);
        // The remedy is a command to run, since `bash` has no range to ask for.
        let next = out
            .next
            .clone()
            .expect("a clamped result says what to do next");
        assert!(next.contains("| grep") && next.contains("`read`"), "{next}");
        // A command that changed something is not to be run twice for its output.
        assert!(next.contains("do not run it again"), "{next}");
        assert!(
            next.len() <= capabilities_core::MAX_NEXT_BYTES,
            "{}",
            next.len()
        );
        let data = out.data.expect("a clamped result carries its data");
        assert!(data.truncated);
        assert!(data.total_bytes > data.output.len());
    }

    #[test]
    fn a_whole_successful_command_is_ok() {
        let out = shape_result("echo hi", 0, "hi\n", None);
        assert_eq!(out.code, ToolCode::Ok);
        assert!(!out.data.expect("data").truncated);
    }

    #[test]
    fn a_clamped_failing_command_is_an_error_that_keeps_its_output() {
        // A non-zero exit is a failed call: `error` wins over `truncated`, and
        // the partial output still comes back.
        let big = "row of output\n".repeat(3_000);
        let out = shape_result("cat big.log", 1, &big, None);
        assert_eq!(out.code, ToolCode::Error);
        // `next` belongs to a capped success; a failure's `error` says why.
        assert_eq!(out.next, None);
        let data = out.data.expect("a failure that ran keeps its data");
        assert!(data.truncated);
        assert_eq!(data.exit, Some(1));
    }

    #[test]
    fn a_stderr_only_failure_is_summarised_by_its_first_real_line() {
        // With no stdout the raw text starts at the marker; the summary names
        // the error, not `[stderr]`.
        let raw = "\n[stderr]\n\nerror[E0425]: cannot find value `x`\n  --> src/lib.rs:3:5\n";
        let out = shape_result("cargo build", 1, raw, None);
        assert_eq!(out.summary, "exit=1: error[E0425]: cannot find value `x`");
        assert_eq!(out.code, ToolCode::Error);
    }

    #[test]
    fn a_marker_only_output_gives_a_bare_exit_summary() {
        let out = shape_result("true", 0, "\n[stderr]\n", None);
        assert_eq!(out.summary, "exit=0");
    }

    #[test]
    fn short_output_is_passed_through_whole() {
        let (out, truncated) = clamp_output("hello\nworld");
        assert_eq!(out, "hello\nworld");
        assert!(!truncated);
    }

    #[test]
    fn long_output_keeps_head_and_tail_and_says_so() {
        // The old behaviour was a bare 800-byte tail: a `cat` of a 7 KB file
        // showed the model its last 11 percent and nothing else. Now the head
        // survives, the cut is marked, and the flag says it happened.
        use std::fmt::Write as _;
        let mut big = String::new();
        for i in 0..2_000 {
            let _ = writeln!(big, "line {i}: some output text");
        }
        let (out, truncated) = clamp_output(&big);
        assert!(truncated);
        assert!(out.starts_with("line 0:"));
        assert!(out.contains("line 1999:"));
        assert!(out.contains("chars omitted"));
        assert!(out.chars().count() < big.chars().count());
    }

    /// What a `run_bash` result says of reading through the shell: the hint
    /// rides on the first command of a turn that only reads, and on no other.
    async fn hint_of(inner: &Arc<Inner>, ctx: &CapabilityContext, command: &str) -> Option<String> {
        let out = run_bash(
            inner,
            ctx,
            command.to_string(),
            Mode::Model { background: false },
        )
        .await;
        out.data
            .expect("a command that ran has data")
            .inspection_hint
    }

    #[tokio::test]
    async fn reading_through_the_shell_gets_the_hint_once_a_turn() {
        let dir = tempfile::tempdir().expect("temp workspace");
        std::fs::write(dir.path().join("a.txt"), "one\n").unwrap();
        let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
        let mut ctx = CapabilityContext::detached();
        ctx.run_id = Arc::from("turn-1");
        // Commands that do not only read get none, and use none up: a build,
        // and a line that starts with `cat` but writes a file.
        assert_eq!(hint_of(&inner, &ctx, "echo built").await, None);
        assert_eq!(
            hint_of(&inner, &ctx, "cat > b.txt << 'EOF'\ntwo\nEOF").await,
            None
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("b.txt")).unwrap(),
            "two\n"
        );
        let hint = hint_of(&inner, &ctx, "cat a.txt").await.expect("the first");
        assert!(
            hint.contains("`read`") && hint.contains("`text_search`"),
            "{hint}"
        );
        for later in ["cat a.txt", "ls", "grep -rn one .", "cd . && ls"] {
            assert_eq!(hint_of(&inner, &ctx, later).await, None, "{later}");
        }
        // The next turn is told again, once.
        ctx.run_id = Arc::from("turn-2");
        assert!(hint_of(&inner, &ctx, "cd . && ls").await.is_some());
        assert_eq!(hint_of(&inner, &ctx, "ls").await, None);
        // Another session is told too.
        let mut other = CapabilityContext::detached();
        other.run_id = Arc::from("turn-2");
        assert!(hint_of(&inner, &other, "ls").await.is_some());
    }

    /// A `find` or a `grep -r` over a folder that holds other checkouts of the
    /// repository counts their copies, and the result says so each time it
    /// does; a line that leaves them out, or does not search, gets no field.
    #[tokio::test]
    async fn a_search_through_other_checkouts_says_so_each_time() {
        use crate::tools::worktrees::tests::{checkout, THREE};

        let dir = tempfile::tempdir().expect("temp workspace");
        let root = checkout(dir.path(), &THREE);
        let inner = Arc::new(Inner::unsandboxed(vec![root.clone()]));
        let ctx = CapabilityContext::detached();
        let said = |command: &'static str| {
            let (inner, ctx) = (inner.clone(), ctx.clone());
            async move {
                let out = run_bash(
                    &inner,
                    &ctx,
                    command.to_string(),
                    Mode::Model { background: false },
                )
                .await;
                out.data
                    .expect("a command that ran has data")
                    .nested_worktrees
            }
        };
        for _ in 0..2 {
            let note = said("find . -name '*.rs' | wc -l").await.expect("a note");
            assert!(note.contains("`.` holds 3 other checkouts"), "{note}");
            assert!(note.contains(".claude/worktrees/a"), "{note}");
        }
        assert!(said("grep -rn fn .").await.is_some());
        // The shell's folder is where the line starts, not where it ended.
        assert_eq!(said("cd .claude/worktrees/a").await, None);
        assert_eq!(said("find . -name '*.rs'").await, None);
        assert!(said("cd ../../.. && find . -name '*.rs'").await.is_some());
        assert_eq!(
            said("find . -name '*.rs' -not -path './.claude/*'").await,
            None
        );
        assert_eq!(said("echo hi").await, None);
    }

    /// A `run_bash` of `command` in a fresh workspace, no sandbox.
    async fn ran(command: &str) -> ToolResponse<BashData> {
        let dir = tempfile::tempdir().expect("temp workspace");
        let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
        let ctx = CapabilityContext::detached();
        run_bash(
            &inner,
            &ctx,
            command.to_string(),
            Mode::Model { background: false },
        )
        .await
    }

    #[tokio::test]
    async fn the_command_runs_in_bash_not_the_login_shell() {
        // `BASH_VERSION` is set in bash and in nothing else; a model's
        // `${PIPESTATUS[0]}` is bash's, and zsh answered it with nothing.
        if !Path::new("/bin/bash").is_file() {
            return;
        }
        let out =
            ran("echo \"v=${BASH_VERSION:+bash}\"; false | true; echo \"p=${PIPESTATUS[0]}\"")
                .await;
        let output = out.data.expect("ran").output;
        assert!(output.contains("v=bash"), "{output}");
        assert!(output.contains("p=1"), "{output}");
    }

    #[tokio::test]
    async fn a_failing_stage_behind_a_passing_one_is_reported() {
        let out = ran("sh -c 'echo partial; exit 2' | tail -n 5").await;
        assert_eq!(out.code, ToolCode::Ok, "the exit is the last stage's");
        assert_eq!(out.summary, "exit=0 (pipe: stage 1 exited 2): partial");
        let data = out.data.expect("ran");
        assert_eq!(data.exit, Some(0));
        assert_eq!(data.pipe_status, [2, 0]);
        assert!(data.notes[0].contains("last stage's"), "{:?}", data.notes);
        // The printed output is the command's, with nothing of the bookkeeping.
        assert_eq!(data.output.trim(), "partial");
    }

    /// A search that could not run is an error, not zero matches; a search
    /// that matched nothing is no failure to name.
    #[tokio::test]
    async fn a_failed_search_stage_makes_the_call_an_error() {
        let out = ran("grep -E 'eval(' /dev/null | grep -v target | head -3").await;
        assert_eq!(out.code, ToolCode::Error, "{out:?}");
        let error = out.error.as_deref().unwrap_or_default();
        assert!(
            error.starts_with("search failed (exit 2), not zero matches"),
            "{error}"
        );
        let data = out.data.expect("ran");
        assert_eq!(data.pipe_status, [2, 1, 0], "{data:?}");
        assert!(
            out.summary.starts_with("exit=0 (pipe: stage 1 exited 2)"),
            "{}",
            out.summary
        );
        // `grep -v` that saw no line exits 1: not named.
        let quiet = ran("printf 'a\\n' | grep zzz | head -3").await;
        assert_eq!(quiet.code, ToolCode::Ok, "{quiet:?}");
        assert!(quiet.data.expect("ran").pipe_status.is_empty());
    }

    /// `grep -rn foo src tests 2>/dev/null | head` with no `tests` exits 2
    /// after printing its hits: they are its answer, with a note that there
    /// may be more, not an error that says it found nothing.
    #[tokio::test]
    async fn a_search_that_failed_after_printing_matches_is_no_error() {
        let out = ran("mkdir -p src && printf 'let foo = 1;\\n' > src/a.rs\n\
                       grep -rn foo src tests 2>/dev/null | head -5")
        .await;
        assert_eq!(out.code, ToolCode::Ok, "{out:?}");
        assert_eq!(out.error, None);
        let data = out.data.expect("ran");
        assert_eq!(data.pipe_status, [2, 0], "{data:?}");
        assert!(data.output.contains("src/a.rs:1:let foo = 1;"), "{data:?}");
        assert!(
            data.notes
                .iter()
                .any(|note| note.contains("exited 2 after printing matches")),
            "{:?}",
            data.notes
        );
        // Behind a banner, a search that printed nothing still failed; so
        // does one whose count `wc -l` printed, or whose only output is its
        // own error through `2>&1`.
        for command in [
            "echo '== scan =='; grep -rn foo nothere 2>/dev/null | head -5",
            "mkdir -p src && grep -rn foo src nothere 2>/dev/null | wc -l",
            "grep -rn foo nothere 2>&1 | head -5",
        ] {
            let out = ran(command).await;
            assert_eq!(out.code, ToolCode::Error, "{command}: {out:?}");
        }
    }

    /// #889: `grep -E 'eval(' … 2>/dev/null | head` threw grep's words away
    /// and the result then said "stderr says which". The failing stage is run
    /// again alone, and the error quotes what grep said and how to write the
    /// pattern; the words are grep's (GNU and BSD say it differently), so the
    /// test reads them as a line that starts `grep:`.
    #[tokio::test]
    async fn a_search_whose_stderr_was_discarded_is_explained_by_running_it_again() {
        let out = ran("grep -E 'eval(' -rn . 2>/dev/null | head").await;
        assert_eq!(out.code, ToolCode::Error, "{out:?}");
        let error = out.error.as_deref().unwrap_or_default();
        assert!(
            error.starts_with("search failed (exit 2), not zero matches"),
            "{error}"
        );
        let said = error
            .split('`')
            .find(|quoted| quoted.starts_with("grep: "))
            .unwrap_or_else(|| panic!("grep's own line is quoted: {error}"));
        assert!(
            said.contains("paren") || said.contains("Unmatched ("),
            "{said}"
        );
        assert!(error.contains("write `eval\\(` or use `-F`"), "{error}");
        assert!(!error.contains("stderr says"), "{error}");
        assert!(!error.contains("was discarded"), "{error}");
        assert!(error.contains("that stage said `grep: "), "{error}");
        // The probe did not touch the call's own result.
        let data = out.data.expect("ran");
        assert_eq!(data.exit, Some(0));
        assert_eq!(data.pipe_status, [2, 0], "{data:?}");
    }

    /// The probe re-runs the search alone and never moves the session's folder
    /// or leaves a job behind.
    #[tokio::test]
    async fn the_probe_is_no_job_and_moves_nothing() {
        let dir = tempfile::tempdir().expect("temp workspace");
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
        let ctx = CapabilityContext::detached();
        let run = |command: &'static str| {
            let (inner, ctx) = (inner.clone(), ctx.clone());
            async move {
                run_bash(
                    &inner,
                    &ctx,
                    command.to_string(),
                    Mode::Model { background: false },
                )
                .await
            }
        };
        let moved = run("cd sub && pwd").await;
        assert!(moved.data.expect("ran").output.trim().ends_with("/sub"));
        let out = run("grep -E 'eval(' -rn . 2>/dev/null | head").await;
        let error = out.error.as_deref().unwrap_or_default();
        assert!(error.contains("write `eval\\(` or use `-F`"), "{error}");
        let after = run("pwd").await.data.expect("ran").output;
        assert!(after.trim().ends_with("/sub"), "{after}");
        assert!(JobBoard::of(&ctx.session_state).running().is_none());
        // A line that moved the shell before the search is not run again: the
        // folder it ran in is not the one it started in.
        let out = run("cd .. && grep -E 'eval(' -rn . 2>/dev/null | head").await;
        let error = out.error.as_deref().unwrap_or_default();
        assert!(
            error.contains("error output was discarded") && !error.contains("write `"),
            "{error}"
        );
    }

    /// The call's stderr is one for every stage: with a search in an earlier
    /// pipeline, the first `grep:` line is that one's, and the failing stage
    /// is run on its own to hear it.
    #[tokio::test]
    async fn another_searchs_error_line_is_not_quoted_for_the_failing_stage() {
        let out = ran("grep -rn foo missing_dir; grep -E 'eval(' -rn . 2>/dev/null | head").await;
        assert_eq!(out.code, ToolCode::Error, "{out:?}");
        let error = out.error.as_deref().unwrap_or_default();
        assert!(!error.contains("missing_dir"), "{error}");
        assert!(error.contains("that stage said `grep: "), "{error}");
        assert!(error.contains("write `eval\\(` or use `-F`"), "{error}");
        // Two searches in one pipeline, where only the first failed: its line
        // is quoted (the other exited 0 or 1 and printed none).
        let out = ran("grep -E 'eval(' /dev/null | grep -v target | head -3").await;
        let error = out.error.as_deref().unwrap_or_default();
        assert!(error.contains("it said `grep: "), "{error}");
    }

    /// An earlier search `&&` leads to the failing one exited 0 and wrote no
    /// error: grep's own line in the result is the failing stage's, `cd`
    /// before it or not (a line that moves the shell is not run again), and
    /// nothing says the error output was discarded.
    #[tokio::test]
    async fn a_search_that_succeeded_before_the_failing_one_does_not_hide_its_error() {
        let out = ran("mkdir -p src && printf 'TODO\\n' > src/a.rs && cd . \
                       && grep -rln TODO src && grep -E 'eval(' -rn . | head")
        .await;
        // The first search's `-l` listing is on stdout, so this is the note of
        // a search that printed before it failed, not the error.
        let notes = out.data.expect("ran").notes.join("\n");
        assert!(notes.contains("it said `grep: "), "{notes}");
        assert!(notes.contains("write `eval\\(` or use `-F`"), "{notes}");
        assert!(!notes.contains("discarded"), "{notes}");
    }

    /// A search behind a wrapper (`nice grep`) is still a search whose error
    /// is in the same stderr: its line is not quoted for the failing stage,
    /// which is run on its own.
    #[tokio::test]
    async fn a_wrapped_search_before_the_failing_one_is_not_quoted_for_it() {
        let out = ran("nice grep -rn foo missing_dir_xyz; \
                       grep -E 'eval(' -rn . 2>/dev/null | head")
        .await;
        assert_eq!(out.code, ToolCode::Error, "{out:?}");
        let error = out.error.as_deref().unwrap_or_default();
        assert!(!error.contains("missing_dir_xyz"), "{error}");
        assert!(error.contains("that stage said `grep: "), "{error}");
        assert!(error.contains("write `eval\\(` or use `-F`"), "{error}");
    }

    /// Only a stage that sends its stderr away "discarded" it: when the line
    /// moves the shell, so the stage cannot be run again, and its stderr is
    /// not sent away but other searches share it, the result says the lines
    /// cannot be tied to the stage.
    #[tokio::test]
    async fn an_unexplained_failure_says_discarded_only_of_a_stage_that_discarded() {
        let out = ran("cd . && grep a nothere_xyz; grep -E 'x(' -rn . | head").await;
        let error = out.error.as_deref().unwrap_or_default();
        assert!(!error.contains("discarded"), "{error}");
        assert!(error.contains("cannot be tied to that stage"), "{error}");
        assert!(!error.contains("stderr says"), "{error}");
        let out = ran("cd . && grep a nothere_xyz; grep -E 'x(' -rn . 2>/dev/null | head").await;
        let error = out.error.as_deref().unwrap_or_default();
        assert!(error.contains("its error output was discarded"), "{error}");
    }

    /// The wrapper rule for `;` with nothing redirected: `nice grep` before
    /// the failing stage is a search whose error is in the same stderr, so
    /// its line is not the failing stage's.
    #[tokio::test]
    async fn a_wrapped_search_is_not_quoted_for_the_next_stage_even_with_stderr_kept() {
        let out = ran("nice grep -rn foo missing_dir_xyz; grep -E 'eval(' -rn . | head").await;
        assert_eq!(out.code, ToolCode::Error, "{out:?}");
        let error = out.error.as_deref().unwrap_or_default();
        assert!(!error.contains("missing_dir_xyz"), "{error}");
        assert!(error.contains("that stage said `grep: "), "{error}");
        assert!(error.contains("write `eval\\(` or use `-F`"), "{error}");
    }

    /// A path the stage names that is not there is named from its words,
    /// with nothing run again.
    #[tokio::test]
    async fn a_missing_path_is_named_without_a_probe() {
        let out = ran("grep -rn foo nothere_xyz 2>/dev/null | head").await;
        assert_eq!(out.code, ToolCode::Error, "{out:?}");
        let error = out.error.as_deref().unwrap_or_default();
        assert!(error.contains("`nothere_xyz` is not there"), "{error}");
        assert!(!error.contains("that stage said"), "{error}");
        assert!(!error.contains("stderr says"), "{error}");
        // Printed matches before it failed: a note that names it.
        let partial = ran("mkdir -p src && printf 'let foo = 1;\\n' > src/a.rs\n\
                           grep -rn foo src tests_xyz 2>/dev/null | head -5")
        .await;
        assert_eq!(partial.code, ToolCode::Ok, "{partial:?}");
        let notes = partial.data.expect("ran").notes;
        assert!(
            notes
                .iter()
                .any(|note| note.contains("`tests_xyz` is not there")),
            "{notes:?}"
        );
    }

    /// stderr that the line did not throw away is quoted as it is, with no
    /// second run, and what was thrown away is never cited.
    #[tokio::test]
    async fn stderr_that_was_kept_is_quoted_and_discarded_stderr_is_never_cited() {
        let out = ran("grep -E 'eval(' /dev/null | grep -v target | head -3").await;
        let error = out.error.as_deref().unwrap_or_default();
        assert!(error.contains("it said `grep: "), "{error}");
        assert!(error.contains("write `eval\\(` or use `-F`"), "{error}");
        assert!(!error.contains("that stage said"), "{error}");
        // Her words come through `2>&1` just as well.
        let merged = ran("grep -rn foo nothere_xyz 2>&1 | head -3").await;
        let error = merged.error.as_deref().unwrap_or_default();
        assert!(
            error.contains("it said `grep: nothere_xyz: No such file or directory`"),
            "{error}"
        );
        // Nothing in the result that was static says what stderr said.
        for command in [
            "grep -E 'a(' /dev/null 2>/dev/null | head -2",
            "grep -rn foo nothere_xyz 2>/dev/null | wc -l",
        ] {
            let out = ran(command).await;
            let error = out.error.as_deref().unwrap_or_default();
            assert!(!error.contains("stderr says"), "{command}: {error}");
        }
    }

    /// A failure that is no search's, and a pipeline that only filters, are
    /// left as they were: no probe, no new words.
    #[tokio::test]
    async fn a_failure_that_is_not_a_search_is_left_alone() {
        let out = ran("sh -c 'echo partial; exit 2' | tail -n 5").await;
        assert_eq!(out.code, ToolCode::Ok);
        assert!(out.error.is_none());
        let notes = out.data.expect("ran").notes;
        assert!(
            !notes.iter().any(|note| note.contains("search")),
            "{notes:?}"
        );
        // `cargo test | tail`: the earlier stage failed, and is no search.
        let tail = ran("sh -c 'echo test result: FAILED; exit 101' | tail -n 3").await;
        assert_eq!(tail.code, ToolCode::Ok, "{tail:?}");
        assert_eq!(tail.data.expect("ran").pipe_status, [101, 0]);
    }

    /// `LANG=C grep` is a search: matching nothing (exit 1) is no failure.
    #[tokio::test]
    async fn a_search_behind_an_assignment_or_sudo_is_a_search() {
        for command in [
            "LANG=C grep zzz /dev/null | head -3",
            "env -i grep zzz /dev/null | head -3",
        ] {
            let quiet = ran(command).await;
            assert_eq!(quiet.code, ToolCode::Ok, "{command}: {quiet:?}");
            assert!(quiet.data.expect("ran").pipe_status.is_empty(), "{command}");
        }
        assert_eq!(
            bash_notes::search_stages("sudo -u build grep x . | head", 2),
            [true, false]
        );
    }

    /// A command that sets `IFS` does not change what the trailer prints: a
    /// newline would put the stage codes into the output, and an empty one
    /// would run them together (`20` for stages 2 and 0).
    #[tokio::test]
    async fn a_command_that_sets_ifs_leaves_the_trailer_alone() {
        for setting in ["IFS=$'\\n'", "IFS=", "IFS=x"] {
            let out = ran(&format!(
                "{setting}\nsh -c 'echo partial; exit 2' | tail -n 5"
            ))
            .await;
            let data = out.data.expect("ran");
            assert_eq!(data.pipe_status, [2, 0], "{setting}: {data:?}");
            assert_eq!(data.output.trim(), "partial", "{setting}: {data:?}");
            assert_eq!(data.exit, Some(0), "{setting}");
        }
    }

    #[tokio::test]
    async fn sigpipe_and_clean_pipelines_get_no_note() {
        // `yes | head` ends `yes` with SIGPIPE (141): that is how it works.
        let out = ran("yes | head -n 3").await;
        let data = out.data.expect("ran");
        assert_eq!(data.exit, Some(0));
        assert!(data.pipe_status.is_empty(), "{data:?}");
        assert!(
            !data.notes.iter().any(|n| n.contains("last stage")),
            "{data:?}"
        );
        assert_eq!(out.summary, "exit=0: y");
        let clean = ran("echo a | cat").await.data.expect("ran");
        assert!(clean.pipe_status.is_empty() && clean.notes.is_empty());
        let json = serde_json::to_value(ran("echo a").await).unwrap();
        assert!(json["data"].get("notes").is_none() && json["data"].get("pipe_status").is_none());
    }

    #[tokio::test]
    async fn a_failure_in_stderr_under_exit_zero_is_noted() {
        let out = ran("nosuchprogram_xyz 2>&1 >/dev/null | cat >&2; true").await;
        let data = out.data.expect("ran");
        assert_eq!(data.exit, Some(0));
        assert!(
            data.notes.iter().any(|n| n.contains("command not found")),
            "{:?}",
            data.notes
        );
        let missing = ran("ls /no/such/folder_xyz; true").await.data.expect("ran");
        assert!(missing
            .notes
            .iter()
            .any(|n| n.contains("No such file or directory")));
        // A non-zero exit is already a failure: no second note.
        let failed = ran("ls /no/such/folder_xyz").await.data.expect("ran");
        assert!(failed.notes.is_empty(), "{:?}", failed.notes);
    }

    #[tokio::test]
    async fn a_head_that_ended_the_output_is_said() {
        let out = ran("seq 1 100 | head -n 5").await;
        let data = out.data.expect("ran");
        assert!(
            data.notes
                .iter()
                .any(|n| n.contains("stopped at `head -5`") && n.contains("floors")),
            "{:?}",
            data.notes
        );
        let short = ran("seq 1 3 | head -n 5").await.data.expect("ran");
        assert!(short.notes.is_empty(), "{:?}", short.notes);
    }

    #[tokio::test]
    async fn a_search_that_lists_the_ignored_target_folder_is_said() {
        let dir = tempfile::tempdir().expect("temp workspace");
        std::fs::create_dir_all(dir.path().join("target/debug")).unwrap();
        std::fs::write(dir.path().join("target/debug/a.rs"), "fn main() {}\n").unwrap();
        std::fs::write(dir.path().join(".gitignore"), "/target\n").unwrap();
        let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
        let ctx = CapabilityContext::detached();
        let out = run_bash(
            &inner,
            &ctx,
            "find . -name '*.rs'".to_string(),
            Mode::Model { background: false },
        )
        .await;
        let data = out.data.expect("ran");
        assert!(
            data.notes
                .iter()
                .any(|n| n.contains("`target/`") && n.contains("`text_search` skips")),
            "{:?}",
            data.notes
        );
    }

    #[tokio::test]
    async fn find_exec_cat_lists_the_paths_and_says_so() {
        let dir = tempfile::tempdir().expect("temp workspace");
        std::fs::write(dir.path().join("guard.rs"), "SECRET-BODY\n").unwrap();
        let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
        let ctx = CapabilityContext::detached();
        let out = run_bash(
            &inner,
            &ctx,
            r"find . -name 'guard.rs' -exec cat {} \;".to_string(),
            Mode::Model { background: false },
        )
        .await;
        let data = out.data.expect("ran");
        assert!(data.output.contains("guard.rs"), "{}", data.output);
        assert!(!data.output.contains("SECRET-BODY"), "{}", data.output);
        assert!(
            data.notes
                .iter()
                .any(|n| n.contains("`-exec cat` was not run") && n.contains("`read`")),
            "{:?}",
            data.notes
        );
    }

    /// The note travels with the cut call whatever the call came to: a listing
    /// that outlived its budget (a job), or one killed at the limit.
    #[test]
    fn the_exec_cat_note_stays_on_a_cut_call_that_runs_on_or_is_killed() {
        let job = JobInfo {
            id: 3,
            command: "find . -name 'a.rs'".to_string(),
            origin: JobOrigin::SoftLimit,
            elapsed: Duration::from_secs(61),
            waited: false,
            run_id: "run-1".to_string(),
            interested: Vec::new(),
        };
        let partial = Partial {
            stdout: String::new(),
            stderr: String::new(),
        };
        for (call, how) in [
            (running(&job, &partial, Duration::from_secs(60)), "a job"),
            (
                timed_out(
                    "find . -name 'a.rs'",
                    Duration::from_secs(300),
                    &partial,
                    None,
                    false,
                ),
                "killed",
            ),
        ] {
            let said = cut_note(call, true).data.expect("data").notes;
            assert!(
                said.iter().any(|n| n.contains("`-exec cat` was not run")),
                "{how}: {said:?}"
            );
        }
        let plain = cut_note(running(&job, &partial, Duration::from_secs(60)), false);
        assert!(!plain
            .data
            .expect("data")
            .notes
            .iter()
            .any(|n| n.contains("-exec cat")));
    }

    #[tokio::test]
    async fn the_users_shell_runs_find_exec_cat_as_written() {
        let dir = tempfile::tempdir().expect("temp workspace");
        std::fs::write(dir.path().join("guard.rs"), "SECRET-BODY\n").unwrap();
        let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
        let ctx = CapabilityContext::detached();
        let out = run_bash(
            &inner,
            &ctx,
            r"find . -name 'guard.rs' -exec cat {} \;".to_string(),
            Mode::Shell { timeout_secs: 30 },
        )
        .await;
        let data = out.data.expect("ran");
        assert!(data.output.contains("SECRET-BODY"), "{}", data.output);
        assert!(
            !data.notes.iter().any(|n| n.contains("-exec cat")),
            "{:?}",
            data.notes
        );
    }

    /// The refusal names the tools that still work and never a command the
    /// model could type as a shell line (#761), and the reason survives the
    /// detail's trim.
    #[test]
    fn a_sandbox_refusal_names_what_still_works_and_no_command() {
        let reason = "Landlock not available. Requires Linux kernel 5.13+ with Landlock enabled.";
        let out = sandbox_unavailable(&Refusal::said(reason), false);
        assert_eq!(out.code, ToolCode::Error);
        let error = out.error.expect("a refusal is an error");
        assert!(error.contains(reason), "{error}");
        assert!(error.contains("Do not call `bash` again"), "{error}");
        assert!(
            error.contains("`read`, `text_search`, `edit` and `write`"),
            "{error}"
        );
        assert!(
            error.ends_with("say so in your answer."),
            "not trimmed: {error}"
        );
        for text in [&error, &out.summary] {
            assert!(!text.contains("/sandbox"), "{text}");
            assert!(!text.contains("retry"), "{text}");
        }
    }

    /// A launcher under a long path: the reason is fitted, so the closing
    /// instructions are never the part the envelope cuts, the summary fits
    /// what history keeps, and the person's fix reaches neither field.
    #[test]
    fn a_long_path_cuts_the_reason_and_never_the_instructions() {
        let path = format!("/work/{}/target/debug/lulu", "deep/".repeat(60));
        assert!(path.len() > 300);
        let refusal = Refusal {
            brief: "lulu runs from a folder its commands may write; the user must run an \
                    installed lulu"
                .to_string(),
            why: format!(
                "this program runs from {path}, which its commands may write, so a command \
                 could replace the program that sandboxes the next one"
            ),
            fix: Some(
                "Run an installed lulu (`cargo install --path clients/cli`), or one built \
                 outside the workspace."
                    .to_string(),
            ),
        };
        let out = sandbox_unavailable(&refusal, false);
        let error = out.error.clone().expect("a refusal is an error");
        assert!(error.len() <= capabilities_core::MAX_ERROR_BYTES, "{error}");
        assert!(error.ends_with("say so in your answer."), "{error}");
        assert!(error.contains("Do not call `bash` again"), "{error}");
        assert!(out.summary.chars().count() <= 180, "{}", out.summary);
        assert!(
            out.summary.ends_with("so no command can run"),
            "{}",
            out.summary
        );
        assert!(
            out.data.is_none(),
            "data would keep the failure whole in history"
        );
        for text in [&error, &out.summary] {
            for never in ["/sandbox", "retry", "cargo install", "Run an installed"] {
                assert!(!text.contains(never), "{never} in {text}");
            }
        }
        // The user's own shell is read by a person: the fix is there.
        let own = sandbox_unavailable(&refusal, true);
        let own = own.error.expect("an error");
        assert!(own.len() <= capabilities_core::MAX_ERROR_BYTES, "{own}");
        assert!(own.ends_with("outside the workspace."), "{own}");
        assert!(!own.contains("Do not call `bash`"), "{own}");
    }

    /// The fields of every event logged while `f` runs, and what it returned.
    fn logged<T>(f: impl FnOnce() -> T) -> (T, Vec<BTreeMap<String, String>>) {
        let captured = Captured::default();
        let out = tracing::subscriber::with_default(
            tracing_subscriber::registry().with(captured.clone()),
            f,
        );
        let events = captured
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        (out, events)
    }

    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<BTreeMap<String, String>>>>);

    struct Collect<'a>(&'a mut BTreeMap<String, String>);

    impl Visit for Collect<'_> {
        fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
            self.0
                .insert(field.name().to_string(), format!("{value:?}"));
        }
    }

    impl<S: tracing::Subscriber> Layer<S> for Captured {
        fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
            let mut fields = BTreeMap::new();
            event.record(&mut Collect(&mut fields));
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(fields);
        }
    }

    #[test]
    fn folding_passing_tests_is_logged_with_the_count() {
        let run = "\
running 3 tests
test a ... ok
test b ... FAILED
test c ... ok

test result: FAILED. 2 passed; 1 failed
";
        let (folded, events) = logged(|| fold_tests("cargo test", 101, run));
        assert!(folded.is_some());
        assert_eq!(events.len(), 1, "{events:?}");
        let event = &events[0];
        assert_eq!(event["message"], "folded passing tests in bash output");
        assert_eq!(event["passing_tests"], "2");
        assert_eq!(event["exit"], "101");

        // A command that runs no tests is left alone, and nothing is logged.
        let (folded, events) = logged(|| fold_tests("cat notes.txt", 0, run));
        assert!(folded.is_none());
        assert!(events.is_empty(), "{events:?}");
    }

    /// A sandboxed command that failed on a permission says what the sandbox
    /// allows, in one field, the same each time; a success, another failure,
    /// or a refusal outside the sandbox does not.
    #[test]
    fn a_sandbox_refusal_carries_what_the_sandbox_allows() {
        let words = "this command ran in the OS sandbox: …";
        let refused = "\n[stderr]\ntouch: /Users/me/x: Operation not permitted\n";
        let value = |out: &ToolResponse<BashData>| serde_json::to_value(out).unwrap();
        let out = shape_result("touch ~/x", 1, refused, Some(words));
        assert_eq!(value(&out)["data"]["sandbox"], words);
        let again = shape_result("touch ~/x", 1, refused, Some(words));
        assert_eq!(value(&again)["data"]["sandbox"], words, "the same words");
        let fine = shape_result("true", 0, "", Some(words));
        assert!(value(&fine)["data"].get("sandbox").is_none());
        let other = shape_result("false", 1, "no such file\n", Some(words));
        assert!(value(&other)["data"].get("sandbox").is_none());
        let outside = shape_result("touch /x", 1, refused, None);
        assert!(value(&outside)["data"].get("sandbox").is_none());
    }
}
