//! The `bash` tool implementation. Runs a shell command and returns the exit
//! code, the output (a test run's passing tests folded into counts, then
//! clamped head-and-tail when long). The schema and wiring live with the
//! `#[tool] bash` method in `lib.rs`.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use capabilities_core::{CapabilityContext, ShellLine};

use crate::format::{clamp_chars_with_hint, MAX_EXCERPT_CHARS};
use crate::response::{BashData, ToolResponse};
use crate::state::{Inner, SandboxError, STATE_OWNER};
use crate::test_output::fold_passing_tests;
use crate::tools::bash_guard::{self, TimeoutGuard};
use crate::tools::bash_notes;
use crate::tools::shell_hint::{self, ShellHint};
use crate::tools::worktrees;

/// Timeout applied when the model passes none.
pub(crate) const DEFAULT_BASH_TIMEOUT_SECS: u32 = 30;

/// Ceiling on the model-chosen `timeout`: the shell is the model's own
/// process, so an unclamped value lets one call hold the turn (and the
/// process group it owns) for as long as it likes.
pub(crate) const MAX_BASH_TIMEOUT_SECS: u32 = 600;

/// The shortest timeout a model may ask for; anything lower is raised to it.
pub(crate) const MIN_BASH_TIMEOUT_SECS: u32 = 1;

/// The seconds a `bash` call runs for: the requested value, defaulted and
/// clamped to [`MIN_BASH_TIMEOUT_SECS`]..=[`MAX_BASH_TIMEOUT_SECS`].
pub(crate) fn effective_secs(requested: Option<u32>) -> u32 {
    requested
        .unwrap_or(DEFAULT_BASH_TIMEOUT_SECS)
        .clamp(MIN_BASH_TIMEOUT_SECS, MAX_BASH_TIMEOUT_SECS)
}

/// The wall-clock budget for a `bash` call (see [`effective_secs`]).
pub(crate) fn effective_timeout(requested: Option<u32>) -> Duration {
    Duration::from_secs(u64::from(effective_secs(requested)))
}

pub(crate) async fn run_bash(
    inner: &Arc<Inner>,
    ctx: &CapabilityContext,
    command: String,
    timeout_secs: Option<u32>,
) -> ToolResponse<BashData> {
    let secs = effective_secs(timeout_secs);
    let guard = ctx.session_state.get_or_insert_with(
        STATE_OWNER,
        bash_guard::GUARD_NAME,
        TimeoutGuard::default,
    );
    if let Some(message) = bash_guard::refusal(guard.last().as_ref(), &command, secs) {
        return ToolResponse::error("refused: the same command timed out", message);
    }
    // Where the line starts: the shell may end the command somewhere else.
    let started_in =
        capabilities_core::shell_cwd_now(ctx).or_else(|| inner.workspace.first().cloned());
    let output = match inner
        .bash(ctx, &command, effective_timeout(timeout_secs))
        .await
    {
        Ok(o) => {
            guard.record_completed();
            o
        }
        Err(SandboxError::Timeout(_)) => {
            guard.record_timeout(&command, secs);
            return timed_out(&command, secs);
        }
        Err(SandboxError::SandboxUnavailable(reason)) => return sandbox_unavailable(&reason),
        Err(e) => return ToolResponse::error("shell error", e.to_string()),
    };
    let raw = if output.stderr.is_empty() {
        output.stdout.clone()
    } else {
        format!("{}\n{STDERR_MARKER}\n{}", output.stdout, output.stderr)
    };
    let mut response = shape_result(&command, output.exit_code, &raw, output.sandbox.as_deref());
    add_notes(
        &mut response,
        &command,
        &output,
        started_in.as_deref(),
        &inner.workspace,
    );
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

/// The cautions a result carries beyond its exit code and output
/// ([`bash_notes`]): a pipeline whose earlier stage failed behind a last stage
/// that did not, an exit of 0 with a failure in stderr, a `head -N` that ended
/// the output, and a search that listed the `target/` build folder. They go in
/// `data.notes`; the pipeline failure is also in the summary, which is what a
/// model reads first.
fn add_notes(
    response: &mut ToolResponse<BashData>,
    command: &str,
    output: &crate::state::BashOutput,
    started_in: Option<&Path>,
    workspace: &[std::path::PathBuf],
) {
    let Some(data) = response.data.as_mut() else {
        return;
    };
    if let Some(failure) = bash_notes::pipe_failure(&output.pipe_status) {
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
        }
    } else if output.exit_code == 0 {
        data.notes
            .extend(bash_notes::failed_with_exit_zero(&output.stderr));
    }
    data.notes
        .extend(bash_notes::head_cap_note(command, &output.stdout));
    data.notes.extend(bash_notes::target_note(
        command,
        &output.stdout,
        started_in,
        workspace,
    ));
}

/// The result of a command the timeout killed: its output is gone, so the
/// message says what the model can do next. Below the maximum the remedy is a
/// larger `timeout`. At the maximum there is none, so the remedy is to run the
/// command in the background and read its output file.
pub(crate) fn timed_out(command: &str, secs: u32) -> ToolResponse<BashData> {
    // The error is kept to 400 characters (`ToolResponse::error`), so the
    // command is clipped short and the remedy stays whole.
    let shown: String = command.chars().take(TIMED_OUT_COMMAND_CHARS).collect();
    let remedy = if secs < MAX_BASH_TIMEOUT_SECS {
        format!("Pass a larger `timeout`, up to {MAX_BASH_TIMEOUT_SECS}, to give it longer.")
    } else {
        format!(
            "At the maximum of {MAX_BASH_TIMEOUT_SECS}s, run it in the background from the \
             workspace root with its output to a file (`<command> > run.log 2>&1 &`), then \
             `read` that file."
        )
    };
    ToolResponse::error(
        format!("timeout after {secs}s"),
        format!(
            "command timed out after {secs}s and was killed, its output discarded: {shown}. \
             {remedy}"
        ),
    )
}

/// The result of a command the sandbox could not be applied to: it did not
/// run (fail-safe, `docs/design/sandbox.md`). The model reads this, not the
/// user, so it names what the model can still do and nothing it cannot: a
/// weak model told about `/sandbox off` typed it as a shell line until the
/// loop guard ended the turn (#761). Turning the sandbox off is the user's
/// setting, which `/status` and the README name.
pub(crate) fn sandbox_unavailable(reason: &str) -> ToolResponse<BashData> {
    ToolResponse::error(
        "denied: the sandbox could not be applied, so no command can run",
        format!(
            "denied: the sandbox could not be applied ({reason}), so no command can run in this \
             session. Do not call `bash` again. `read`, `text_search`, `edit` and `write` still \
             work. If the task needs a command, say so in your answer."
        ),
    )
}

/// How much of a timed-out command its error message repeats.
const TIMED_OUT_COMMAND_CHARS: usize = 120;

/// The line that separates a command's stderr from its stdout in the raw text.
const STDERR_MARKER: &str = "[stderr]";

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
        exit: exit_code,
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
    use std::collections::BTreeMap;
    use std::fmt::Debug;
    use std::sync::{Mutex, PoisonError};

    use capabilities_core::ToolCode;
    use tracing::field::{Field, Visit};
    use tracing_subscriber::layer::{Context, SubscriberExt};
    use tracing_subscriber::Layer;

    use super::*;

    #[test]
    fn the_timeout_is_defaulted_and_clamped() {
        assert_eq!(
            effective_timeout(None),
            Duration::from_secs(u64::from(DEFAULT_BASH_TIMEOUT_SECS))
        );
        assert_eq!(effective_timeout(Some(5)), Duration::from_secs(5));
        // Zero would kill the command before it starts: the floor is one second.
        assert_eq!(effective_timeout(Some(0)), Duration::from_secs(1));
        assert_eq!(
            effective_timeout(Some(MAX_BASH_TIMEOUT_SECS)),
            Duration::from_mins(10)
        );
        // A model asking for an hour, or for u32::MAX, gets the ceiling.
        assert_eq!(effective_timeout(Some(3_600)), Duration::from_mins(10));
        assert_eq!(effective_timeout(Some(u32::MAX)), Duration::from_mins(10));
    }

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
        assert_eq!(data.exit, 1);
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
        let out = run_bash(inner, ctx, command.to_string(), Some(30)).await;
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
                let out = run_bash(&inner, &ctx, command.to_string(), Some(30)).await;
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
        run_bash(&inner, &ctx, command.to_string(), Some(30)).await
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
        assert_eq!(data.exit, 0);
        assert_eq!(data.pipe_status, [2, 0]);
        assert!(data.notes[0].contains("last stage's"), "{:?}", data.notes);
        // The printed output is the command's, with nothing of the bookkeeping.
        assert_eq!(data.output.trim(), "partial");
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
            assert_eq!(data.exit, 0, "{setting}");
        }
    }

    #[tokio::test]
    async fn sigpipe_and_clean_pipelines_get_no_note() {
        // `yes | head` ends `yes` with SIGPIPE (141): that is how it works.
        let out = ran("yes | head -n 3").await;
        let data = out.data.expect("ran");
        assert_eq!(data.exit, 0);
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
        assert_eq!(data.exit, 0);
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
        let out = run_bash(&inner, &ctx, "find . -name '*.rs'".to_string(), Some(30)).await;
        let data = out.data.expect("ran");
        assert!(
            data.notes
                .iter()
                .any(|n| n.contains("`target/`") && n.contains("`text_search` skips")),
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
        let out = sandbox_unavailable(reason);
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

    #[test]
    fn a_timeout_below_the_maximum_names_the_larger_timeout() {
        let out = timed_out("cargo test", 30);
        assert_eq!(out.code, ToolCode::Error);
        assert_eq!(out.summary, "timeout after 30s");
        let error = out.error.expect("a timeout is an error");
        assert!(
            error.contains("command timed out after 30s and was killed"),
            "{error}"
        );
        assert!(error.contains("output discarded"), "{error}");
        assert!(error.contains("larger `timeout`, up to 600,"), "{error}");
        assert!(!error.contains("background"), "{error}");
    }

    #[test]
    fn a_timeout_at_the_maximum_gives_the_background_advice_and_no_larger_timeout() {
        // There is no larger timeout to ask for at the maximum, so the message
        // must not suggest one; it names the background run and the read.
        let long = format!("sleep 1000 {}", "x".repeat(300));
        let out = timed_out(&long, MAX_BASH_TIMEOUT_SECS);
        let error = out.error.expect("a timeout is an error");
        assert!(error.contains("killed"), "{error}");
        assert!(error.contains("At the maximum of 600s"), "{error}");
        assert!(error.contains("run it in the background"), "{error}");
        assert!(error.contains("`read` that file."), "{error}");
        assert!(!error.contains("larger `timeout`"), "{error}");
        // The whole remedy survives `ToolResponse::error`'s 400-character cap.
        assert!(!error.ends_with('…'), "{error}");
        assert!(error.chars().count() < 400, "{}", error.chars().count());
    }

    #[tokio::test]
    async fn a_command_sent_to_the_background_outlives_its_call() {
        // The advice at the maximum says a backgrounded command keeps running
        // after the call returns and writes to its file. Pin that, not just the
        // wording: the call returns at once, and the file fills in later.
        let dir = tempfile::tempdir().expect("temp workspace");
        let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
        let ctx = CapabilityContext::detached();
        let out = run_bash(
            &inner,
            &ctx,
            "(sleep 0.3; echo finished) > run.log 2>&1 &".to_string(),
            None,
        )
        .await;
        assert_eq!(out.code, ToolCode::Ok, "{out:?}");
        tokio::time::sleep(Duration::from_secs(1)).await;
        let written = std::fs::read_to_string(dir.path().join("run.log")).expect("run.log");
        assert!(written.contains("finished"), "{written}");
    }

    /// A `run_bash` call at `timeout` seconds in `ctx`, over a fresh `inner`.
    async fn bash_at(
        inner: &Arc<Inner>,
        ctx: &CapabilityContext,
        command: &str,
        timeout: u32,
    ) -> ToolResponse<BashData> {
        run_bash(inner, ctx, command.to_string(), Some(timeout)).await
    }

    /// The summary a `run_bash` timeout carries (the guard's refusal has its own).
    const TIMED_OUT_AT_ONE: &str = "timeout after 1s";
    const REFUSED: &str = "refused: the same command timed out";

    #[tokio::test]
    async fn a_completed_command_clears_the_timeout_guard() {
        let dir = tempfile::tempdir().expect("temp workspace");
        let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
        let ctx = CapabilityContext::detached();
        assert_eq!(
            bash_at(&inner, &ctx, "sleep 2 && echo finished", 1)
                .await
                .summary,
            TIMED_OUT_AT_ONE
        );
        // Any call that completes clears the slot, whatever its timeout. This
        // one gets a long one: under the gate's load, starting a shell can take
        // more than a second, and a timeout here would refill the slot (#645).
        let completed = bash_at(&inner, &ctx, "echo ok", 30).await;
        assert_eq!(completed.code, ToolCode::Ok, "{completed:?}");
        // The same command through a pipe at the same timeout runs again: the
        // completed call in between cleared the slot.
        let retry = bash_at(&inner, &ctx, "sleep 2 && echo finished | tail -n 20", 1).await;
        assert_eq!(retry.summary, TIMED_OUT_AT_ONE, "{retry:?}");
    }

    #[tokio::test]
    async fn a_later_timeout_replaces_the_one_before_it() {
        let dir = tempfile::tempdir().expect("temp workspace");
        let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
        let ctx = CapabilityContext::detached();
        assert_eq!(
            bash_at(&inner, &ctx, "sleep 2 && echo a", 1).await.summary,
            TIMED_OUT_AT_ONE
        );
        assert_eq!(
            bash_at(&inner, &ctx, "sleep 2 && echo b", 1).await.summary,
            TIMED_OUT_AT_ONE
        );
        // The slot holds B now, so A at the same timeout is not refused.
        let retry = bash_at(&inner, &ctx, "sleep 2 && echo a | tail -n 20", 1).await;
        assert_eq!(retry.summary, TIMED_OUT_AT_ONE, "{retry:?}");
    }

    #[tokio::test]
    async fn the_timeout_guard_is_per_session() {
        let dir = tempfile::tempdir().expect("temp workspace");
        let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
        let first = CapabilityContext::detached();
        let second = CapabilityContext::detached();
        assert_eq!(
            bash_at(&inner, &first, "sleep 2 && echo a", 1)
                .await
                .summary,
            TIMED_OUT_AT_ONE
        );
        // The guard is live in the session that timed out...
        let refused = bash_at(&inner, &first, "sleep 2 && echo a | tail -n 20", 1).await;
        assert_eq!(refused.summary, REFUSED, "{refused:?}");
        // ...and not in another session, which has never timed out.
        let other = bash_at(&inner, &second, "sleep 2 && echo a | tail -n 20", 1).await;
        assert_eq!(other.summary, TIMED_OUT_AT_ONE, "{other:?}");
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
