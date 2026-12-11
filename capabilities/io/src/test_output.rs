//! Folding a test run's passing tests into a count before the model sees the
//! output. This is the half of tool-output clean-up that only `bash` can do:
//! it needs the command (is this a test run at all?) and the exit code (did it
//! fail?). Generic clean-up for every tool (colour codes, progress bars,
//! repeated lines) is the `sanitizer` capability's `after_tool` step.
//!
//! What is folded is narrow on purpose: one line per passing test, in the
//! shapes the common runners print. Every other line stays, in order: each
//! failure, panic, stack trace and captured output, and the final summary. A
//! failed run whose failure the fold cannot recognise keeps its output whole,
//! so a failure in an unfamiliar shape is never folded out of sight.

use std::sync::OnceLock;

use regex::Regex;

/// A test run's output with its passing-test lines folded.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct FoldedTests {
    pub text: String,
    /// How many passing-test lines were folded into markers.
    pub passing: usize,
}

/// The marker that replaces a run of consecutive passing-test lines.
fn marker(count: usize) -> String {
    let noun = if count == 1 { "test" } else { "tests" };
    format!("[… {count} passing {noun} omitted …]")
}

/// Fold the passing-test lines of `output` when `command` runs a test suite.
/// `None` when the command is not a test run, nothing passed, or the run
/// failed (`exit_code != 0`) without a failure the fold can see.
pub(crate) fn fold_passing_tests(
    command: &str,
    exit_code: i32,
    output: &str,
) -> Option<FoldedTests> {
    if !runs_tests(command) {
        return None;
    }
    let lines: Vec<&str> = output.split('\n').collect();
    let plain: Vec<String> = lines.iter().map(|line| strip_escapes(line)).collect();
    if exit_code != 0 && !plain.iter().any(|line| is_failure(line)) {
        return None;
    }
    let mut kept: Vec<String> = Vec::with_capacity(lines.len());
    let mut passing = 0;
    let mut run = 0;
    for (line, plain) in lines.iter().zip(&plain) {
        if is_pass(plain) {
            run += 1;
            continue;
        }
        if run > 0 {
            kept.push(marker(run));
            passing += run;
            run = 0;
        }
        kept.push((*line).to_string());
    }
    if run > 0 {
        kept.push(marker(run));
        passing += run;
    }
    (passing > 0).then(|| FoldedTests {
        text: kept.join("\n"),
        passing,
    })
}

/// Whether `command` runs a test suite: a test runner's own command, or the
/// `test` target of a package manager or task runner. Judged per word, so a
/// runner behind `cd dir &&`, an environment assignment or a pipe still counts.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn runs_tests(command: &str) -> bool {
    let words: Vec<&str> = command
        .split(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')'))
        .filter(|word| !word.is_empty())
        .collect();
    words.iter().enumerate().any(|(i, word)| {
        let program = word.rsplit('/').next().unwrap_or(word);
        match program {
            "pytest" | "jest" | "vitest" | "mocha" | "nextest" => true,
            "cargo" | "go" | "npm" | "pnpm" | "yarn" | "bun" | "just" | "make" | "deno" => words
                .get(i + 1)
                .is_some_and(|next| matches!(*next, "test" | "nextest" | "t")),
            _ => false,
        }
    })
}

/// One passing test, as libtest (`cargo test`), nextest, `go test -v`,
/// `pytest -v`, and jest/vitest/mocha print it.
fn is_pass(line: &str) -> bool {
    static PASS: OnceLock<Regex> = OnceLock::new();
    #[expect(clippy::unwrap_used, reason = "the regex is a constant literal")]
    let pass = PASS.get_or_init(|| {
        Regex::new(concat!(
            r"^(?:",
            r"test \S.* \.\.\. ok",
            r"|\s*PASS \[\s*[\d.]+s\] \S.*",
            r"|\s*--- PASS: \S.*",
            r"|\S+::\S+ PASSED(?: +\[ *\d+%\])?",
            r"|\s*[✓✔√] \S.*",
            r")\s*$",
        ))
        .unwrap()
    });
    pass.is_match(line)
}

/// A failing test or a panic, in the same runners' shapes.
fn is_failure(line: &str) -> bool {
    static FAILURE: OnceLock<Regex> = OnceLock::new();
    #[expect(clippy::unwrap_used, reason = "the regex is a constant literal")]
    let failure = FAILURE.get_or_init(|| {
        Regex::new(concat!(
            r"(?:",
            r"^test \S.* \.\.\. FAILED",
            r"|^\s*FAIL \[",
            r"|^\s*--- FAIL: ",
            r"|^\S+::\S+ (?:FAILED|ERROR)",
            r"|^FAILED \S+::",
            r"|^\s*[✕✗×] \S",
            r"|^FAIL \S",
            r"| panicked at ",
            r")",
        ))
        .unwrap()
    });
    failure.is_match(line)
}

/// `line` without terminal escape sequences, for classifying it. The kept
/// line is the original; the sanitizer strips its colour codes later.
fn strip_escapes(line: &str) -> String {
    static ESCAPE: OnceLock<Regex> = OnceLock::new();
    #[expect(clippy::unwrap_used, reason = "the regex is a constant literal")]
    let escape = ESCAPE.get_or_init(|| Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]").unwrap());
    escape
        .replace_all(line, "")
        .trim_end_matches('\r')
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARGO_RUN: &str = "\
running 5 tests
test a::one ... ok
test a::two ... ok
test a::three ... FAILED
test a::four ... ok
test a::five ... ignored

failures:

---- a::three stdout ----
thread 'a::three' panicked at src/a.rs:10:5:
assertion `left == right` failed
  left: 1
 right: 2
stack backtrace:
   0: core::panicking::panic_fmt

failures:
    a::three

test result: FAILED. 3 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s
";

    #[test]
    fn a_failing_run_keeps_every_failure_and_folds_the_passes() {
        let folded = fold_passing_tests("cargo test", 101, CARGO_RUN).expect("folded");
        assert_eq!(folded.passing, 3);
        let expected = "\
running 5 tests
[… 2 passing tests omitted …]
test a::three ... FAILED
[… 1 passing test omitted …]
test a::five ... ignored
";
        assert!(folded.text.starts_with(expected), "{}", folded.text);
        // Everything after the test lines is untouched: the panic, the trace,
        // the failure list and the summary.
        let tail = &CARGO_RUN[CARGO_RUN.find("\nfailures:").expect("tail")..];
        assert!(folded.text.ends_with(tail), "{}", folded.text);
    }

    #[test]
    fn a_passing_run_folds_to_a_count_and_keeps_the_summary() {
        use std::fmt::Write as _;
        let mut output = String::from("running 142 tests\n");
        for i in 0..142 {
            let _ = writeln!(output, "test t{i} ... ok");
        }
        output.push_str("\ntest result: ok. 142 passed; 0 failed\n");
        let folded = fold_passing_tests("cargo test --workspace", 0, &output).expect("folded");
        assert_eq!(
            folded.text,
            "running 142 tests\n[… 142 passing tests omitted …]\n\ntest result: ok. 142 passed; 0 failed\n"
        );
        assert_eq!(folded.passing, 142);
    }

    #[test]
    fn coloured_pass_lines_are_recognised_and_kept_lines_are_untouched() {
        let output = "test a ... \x1b[32mok\x1b[0m\ntest b ... \x1b[31mFAILED\x1b[0m";
        let folded = fold_passing_tests("cargo test", 101, output).expect("folded");
        assert_eq!(
            folded.text,
            "[… 1 passing test omitted …]\ntest b ... \x1b[31mFAILED\x1b[0m"
        );
    }

    #[test]
    fn other_runners_pass_lines_fold() {
        let cases = [
            (
                "go test -v ./...",
                "--- PASS: TestA (0.00s)\n--- FAIL: TestB (0.00s)",
            ),
            (
                "pytest -v",
                "tests/t.py::test_a PASSED [ 50%]\ntests/t.py::test_b FAILED [100%]",
            ),
            ("npx jest", "  ✓ adds (2 ms)\n  ✕ subtracts (1 ms)"),
            (
                "cargo nextest run",
                "    PASS [   0.004s] lulu a::one\n    FAIL [   0.003s] lulu a::two",
            ),
        ];
        for (command, output) in cases {
            let folded = fold_passing_tests(command, 1, output)
                .unwrap_or_else(|| panic!("{command}: nothing folded"));
            assert_eq!(folded.passing, 1, "{command}");
            assert!(
                folded.text.starts_with("[… 1 passing test omitted …]\n"),
                "{command}: {}",
                folded.text
            );
            assert_eq!(folded.text.lines().count(), 2, "{command}");
        }
    }

    #[test]
    fn a_failed_run_with_no_visible_failure_is_left_whole() {
        let output = "test a ... ok\nerror: linking with `cc` failed: exit status: 1";
        assert_eq!(fold_passing_tests("cargo test", 101, output), None);
    }

    #[test]
    fn only_test_commands_are_folded() {
        let output = "test a ... ok\ntest b ... ok";
        for command in [
            "cat test.log",
            "echo test a ... ok",
            "cargo build",
            "grep ok log",
        ] {
            assert!(!runs_tests(command), "{command}");
            assert_eq!(fold_passing_tests(command, 0, output), None, "{command}");
        }
        for command in [
            "cargo test",
            "cd crates && cargo test -p io",
            "RUST_LOG=off cargo test 2>&1 | tail -50",
            "just test",
            "python -m pytest -q",
            "./node_modules/.bin/jest",
            "npm test",
            "go test ./...",
        ] {
            assert!(runs_tests(command), "{command}");
        }
    }
}
