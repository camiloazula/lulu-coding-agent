//! The `bash` tool implementation. Runs a shell command and returns the exit
//! code, the output (a test run's passing tests folded into counts, then
//! clamped head-and-tail when long), and the key error lines for the model. The schema and wiring live with the `#[tool] bash` method in
//! `lib.rs`.

use std::sync::Arc;
use std::time::Duration;

use capabilities_core::{is_shell_inspection_command, CapabilityContext};

use crate::format::{clamp_chars_with_hint, extract_key_lines, MAX_EXCERPT_CHARS};
use crate::response::{BashData, ToolResponse};
use crate::state::{Inner, SandboxError};
use crate::test_output::fold_passing_tests;

/// Timeout applied when the model passes none.
pub(crate) const DEFAULT_BASH_TIMEOUT_SECS: u32 = 30;

/// Ceiling on the model-chosen `timeout`: the shell is the model's own
/// process, so an unclamped value lets one call hold the turn (and the
/// process group it owns) for as long as it likes.
pub(crate) const MAX_BASH_TIMEOUT_SECS: u32 = 600;

/// The shortest timeout a model may ask for; anything lower is raised to it.
pub(crate) const MIN_BASH_TIMEOUT_SECS: u32 = 1;

/// The wall-clock budget for a `bash` call: the requested seconds, defaulted
/// and clamped to [`MIN_BASH_TIMEOUT_SECS`]..=[`MAX_BASH_TIMEOUT_SECS`].
pub(crate) fn effective_timeout(requested: Option<u32>) -> Duration {
    let secs = requested
        .unwrap_or(DEFAULT_BASH_TIMEOUT_SECS)
        .clamp(MIN_BASH_TIMEOUT_SECS, MAX_BASH_TIMEOUT_SECS);
    Duration::from_secs(u64::from(secs))
}

pub(crate) async fn run_bash(
    inner: &Arc<Inner>,
    ctx: &CapabilityContext,
    command: String,
    timeout_secs: Option<u32>,
) -> ToolResponse<BashData> {
    let timeout = effective_timeout(timeout_secs);
    let output = match inner.bash(ctx, &command, timeout).await {
        Ok(o) => o,
        Err(SandboxError::Timeout(d)) => {
            return ToolResponse::error(
                format!("timeout after {}s", d.as_secs()),
                format!(
                    "command timed out: {}",
                    command.chars().take(200).collect::<String>()
                ),
            );
        }
        Err(e) => return ToolResponse::error("shell error", e.to_string()),
    };
    let raw = if output.stderr.is_empty() {
        output.stdout.clone()
    } else {
        format!("{}\n{STDERR_MARKER}\n{}", output.stdout, output.stderr)
    };
    shape_result(&command, output.exit_code, &raw)
}

/// The line that separates a command's stderr from its stdout in the raw text.
const STDERR_MARKER: &str = "[stderr]";

/// The model-facing result of a command that ran: the exit code, the output
/// (test runs folded, then clamped), the key error lines, and the hint. A
/// clamped output is `truncated` when the command succeeded; a command that
/// exited non-zero is an `error` that still carries its output.
pub(crate) fn shape_result(command: &str, exit_code: i32, raw: &str) -> ToolResponse<BashData> {
    let combined = fold_tests(command, exit_code, raw).unwrap_or_else(|| raw.to_string());
    let key_lines = extract_key_lines(&combined, 10);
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
        key_lines,
        inspection_hint: inspection_hint(command),
    };
    if exit_code != 0 {
        ToolResponse::error_with_data(
            summary,
            format!("command exited with code {exit_code}"),
            data,
        )
    } else if truncated {
        ToolResponse::truncated(summary, data)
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

/// A redirect when the command only inspects files or lists directories. The
/// model is reading through the shell, whose output is clamped and unnumbered,
/// when `read`/`text_search`/`repo_map` return the whole thing. The command
/// still ran; the hint rides along with its result.
pub(crate) fn inspection_hint(command: &str) -> Option<String> {
    is_shell_inspection_command(command).then(|| {
        "this command only reads files or lists directories, and shell output is clamped \
         and unnumbered. Use `read` for a file's full numbered contents or a directory \
         listing, `text_search` for every match with file:line, and `repo_map` for a \
         project overview. Keep `bash` for builds, tests, and scripts."
            .to_string()
    })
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
        let out = shape_result("seq 1 6000", 0, &big);
        assert_eq!(out.code, ToolCode::Truncated);
        let data = out.data.expect("a clamped result carries its data");
        assert!(data.truncated);
        assert!(data.total_bytes > data.output.len());
    }

    #[test]
    fn a_whole_successful_command_is_ok() {
        let out = shape_result("echo hi", 0, "hi\n");
        assert_eq!(out.code, ToolCode::Ok);
        assert!(!out.data.expect("data").truncated);
    }

    #[test]
    fn a_clamped_failing_command_is_an_error_that_keeps_its_output() {
        // A non-zero exit is a failed call: `error` wins over `truncated`, and
        // the partial output still comes back.
        let big = "row of output\n".repeat(3_000);
        let out = shape_result("cat big.log", 1, &big);
        assert_eq!(out.code, ToolCode::Error);
        let data = out.data.expect("a failure that ran keeps its data");
        assert!(data.truncated);
        assert_eq!(data.exit, 1);
    }

    #[test]
    fn a_stderr_only_failure_is_summarised_by_its_first_real_line() {
        // With no stdout the raw text starts at the marker; the summary names
        // the error, not `[stderr]`.
        let raw = "\n[stderr]\n\nerror[E0425]: cannot find value `x`\n  --> src/lib.rs:3:5\n";
        let out = shape_result("cargo build", 1, raw);
        assert_eq!(out.summary, "exit=1: error[E0425]: cannot find value `x`");
        assert_eq!(out.code, ToolCode::Error);
    }

    #[test]
    fn a_marker_only_output_gives_a_bare_exit_summary() {
        let out = shape_result("true", 0, "\n[stderr]\n");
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

    #[test]
    fn reading_through_the_shell_gets_a_redirect_hint() {
        assert!(inspection_hint("cat Cargo.toml").is_some());
        assert!(inspection_hint("grep -rn memory sdk/").is_some());
        assert!(inspection_hint("cd crates && ls").is_some());
        assert!(inspection_hint("cargo test").is_none());
        assert!(inspection_hint("just verify").is_none());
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
}
