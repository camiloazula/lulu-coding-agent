//! Folding a test run's passes: failures kept, the summary, colours, other runners.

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
