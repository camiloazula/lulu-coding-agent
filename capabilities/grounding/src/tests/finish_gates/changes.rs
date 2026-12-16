//! What is a change and what is a run, and the check a failure is told with.

use super::*;

/// A shell line that only writes a file is a change, not a run; one that runs
/// a program and sends its output to a file is a run.
#[tokio::test]
async fn a_shell_line_that_only_writes_a_file_is_a_change_not_a_run() {
    let capability = GroundingCapability::new();
    ran(&capability, "python3 check.py", 0).await;
    ran(&capability, "cat > check.py << 'EOF'\nprint('hi')\nEOF", 0).await;
    match verdict(&capability, "It works now.").await {
        OutputVerdict::Retry(text) => assert_eq!(text, UNVERIFIED_CHANGE),
        OutputVerdict::Accept => panic!("the program was rewritten after its run"),
    }
    // The change made through a heredoc is a change even with no `write`.
    let capability = GroundingCapability::new();
    ran(&capability, "echo 'print(1)' > check.py", 0).await;
    assert!(matches!(
        verdict(&capability, "The implementation is complete.").await,
        OutputVerdict::Retry(_)
    ));
    ran(&capability, "python3 check.py > out.txt 2>&1", 0).await;
    assert!(matches!(
        verdict(&capability, "The implementation is complete.").await,
        OutputVerdict::Accept
    ));
    // `make` writing a log is a run.
    let capability = GroundingCapability::new();
    heard(&capability, "edit", json!({"path": "a.c"}), OK).await;
    ran(&capability, "make > build.log 2>&1", 0).await;
    assert!(matches!(
        verdict(&capability, "It works now.").await,
        OutputVerdict::Accept
    ));
    // A turn that changed nothing is never pestered for a run.
    let capability = GroundingCapability::new();
    heard(&capability, "read", json!({"path": "a.c"}), OK).await;
    assert!(matches!(
        verdict(&capability, "The task is complete.").await,
        OutputVerdict::Accept
    ));
}

/// The way out the bounce offers works: an answer that says it did not verify
/// makes no claim that nothing ran contradicts.
#[tokio::test]
async fn an_answer_that_says_it_did_not_verify_is_accepted() {
    let capability = GroundingCapability::new();
    heard(&capability, "write", json!({"path": "check.py"}), OK).await;
    for answer in [
        "The implementation is complete, but I did not run it.",
        "The task is complete once the tests pass; I haven't run them.",
        "It works now, though this is untested.",
    ] {
        assert!(
            matches!(verdict(&capability, answer).await, OutputVerdict::Accept),
            "{answer}"
        );
    }
    // The same sentence with no such word is bounced.
    assert!(matches!(
        verdict(&capability, "The task is complete once the tests pass.").await,
        OutputVerdict::Retry(_)
    ));
}

#[tokio::test]
async fn the_last_check_failing_is_told_with_its_command_and_diagnostic() {
    let capability = GroundingCapability::new();
    heard(&capability, "write", json!({"path": "a.rs"}), OK).await;
    let command = format!(
        "cd app && cargo test --workspace {}",
        "-- --nocapture ".repeat(8)
    );
    let result =
        json!({"code": "ok", "data": {"exit": 101, "output": "FAILED: 1 test"}}).to_string();
    heard(&capability, "bash", json!({ "command": command }), &result).await;
    let OutputVerdict::Retry(text) = verdict(&capability, "All tests pass now.").await else {
        panic!("a failing check is bounced");
    };
    let shown = shown_command(&command);
    assert!(
        shown.ends_with('…') && shown.chars().count() <= 81,
        "{shown}"
    );
    assert_eq!(
        text,
        format!(
            "You said it works, but `{shown}` failed with exit 101 and no check of its kind has \
             passed since. Fix the code, run it again and say what the result was. Do not \
             change the test to make it pass.\n\nDiagnostic:\nFAILED: 1 test"
        )
    );
    // A change after the failing run: it is the check that must run again.
    heard(&capability, "edit", json!({"path": "a.rs"}), OK).await;
    match verdict(&capability, "All tests pass now.").await {
        OutputVerdict::Retry(text) => assert_eq!(text, failed_check_changed_since(&shown)),
        OutputVerdict::Accept => panic!("bounced"),
    }
}

/// The failing check is told even when no file was changed this turn (the
/// outstanding-failure check never depended on a change).
#[tokio::test]
async fn a_failed_check_is_told_without_any_change() {
    let capability = GroundingCapability::new();
    ran(&capability, "pytest -q", 1).await;
    let OutputVerdict::Retry(text) = verdict(&capability, "The tests pass.").await else {
        panic!("bounced");
    };
    assert!(
        text.starts_with(
            "You said it works, but `pytest -q` failed with exit 1 and no check of its kind has \
             passed since."
        ),
        "{text}"
    );
}

#[tokio::test]
async fn the_check_that_did_not_run_is_told_in_the_new_words() {
    let capability = GroundingCapability::new();
    ran(&capability, "just verify", 127).await;
    let OutputVerdict::Retry(text) = verdict(&capability, "Here is my report.").await else {
        panic!("bounced");
    };
    assert_eq!(
        text,
        "`just verify` did not run (exit 127: the command was not found or could not start), \
         so it checked nothing. Run a check that exists and say what the result was, or say in \
         your answer that you did not verify it."
    );
    let capability = GroundingCapability::new();
    ran(&capability, "cargo test", 126).await;
    let OutputVerdict::Retry(text) = verdict(&capability, "Here is my report.").await else {
        panic!("bounced");
    };
    assert!(text.contains("(exit 126: the command was not found or could not start)"));
    // No exit code at all: the call never finished.
    let capability = GroundingCapability::new();
    heard(
        &capability,
        "bash",
        json!({"command": "cargo test"}),
        r#"{"code":"ok","data":{"output":"x"}}"#,
    )
    .await;
    let OutputVerdict::Retry(text) = verdict(&capability, "Here is my report.").await else {
        panic!("bounced");
    };
    assert_eq!(text, DID_NOT_FINISH);
    // So is a call that was denied.
    let capability = GroundingCapability::new();
    heard(
        &capability,
        "bash",
        json!({"command": "cargo test"}),
        r#"{"code":"error","error":"denied: needs approval"}"#,
    )
    .await;
    let OutputVerdict::Retry(text) = verdict(&capability, "Here is my report.").await else {
        panic!("bounced");
    };
    assert_eq!(text, DID_NOT_FINISH);
}

const DID_NOT_FINISH: &str = "`cargo test` did not finish (it was denied, timed out or could not \
                              start), so it checked nothing. Run a check that can finish and say \
                              what the result was, or say in your answer that you did not verify \
                              it.";

/// An answer that says it did not verify makes no claim the
/// undisclosed-tool-failure rule contradicts, as it makes none for the
/// unrun-change check.
#[tokio::test]
async fn an_answer_that_says_it_could_not_verify_skips_the_check_that_did_not_run() {
    for (exit, answer) in [
        (
            Some(127),
            "I could not verify it: the test command is not installed.",
        ),
        (None, "The change is in, but I could not verify it."),
        (
            Some(127),
            "It is done. I wasn’t able to run anything; unable to verify.",
        ),
        (None, "Done; it is unverified."),
    ] {
        let capability = GroundingCapability::new();
        match exit {
            Some(code) => ran(&capability, "cargo test", code).await,
            None => {
                heard(
                    &capability,
                    "bash",
                    json!({"command": "cargo test"}),
                    r#"{"code":"error","error":"denied: needs approval"}"#,
                )
                .await;
            }
        }
        assert!(
            matches!(verdict(&capability, answer).await, OutputVerdict::Accept),
            "{answer}"
        );
        // The same turn, answered with no such word, is bounced.
        assert!(matches!(
            verdict(&capability, "It is done.").await,
            OutputVerdict::Retry(_)
        ));
    }
}

/// A line that starts with an inspection program and goes on to run another is
/// a run: `Unknown` is not gathering for the unrun-change check.
#[tokio::test]
async fn a_line_that_reads_then_runs_something_is_a_run() {
    for command in [
        "cat input.txt | python3 main.py",
        "ls && cargo test",
        "head -3 data.csv && ./run.sh",
        "cd app && ls && pytest",
    ] {
        let capability = GroundingCapability::new();
        heard(&capability, "edit", json!({"path": "main.py"}), OK).await;
        ran(&capability, command, 0).await;
        assert!(
            matches!(
                verdict(&capability, "It works now.").await,
                OutputVerdict::Accept
            ),
            "{command}"
        );
    }
    // A line that only reads is not.
    let capability = GroundingCapability::new();
    heard(&capability, "edit", json!({"path": "main.py"}), OK).await;
    ran(&capability, "cat main.py | head -5", 0).await;
    assert!(matches!(
        verdict(&capability, "It works now.").await,
        OutputVerdict::Retry(_)
    ));
}

/// A line that edits code in place is a change, not a run; a clean-up after a
/// run is no change, and a line of only `cd`, `true` and `:` did nothing.
#[tokio::test]
async fn an_in_place_edit_is_a_change_and_a_clean_up_is_not() {
    for command in [
        "sed -i 's/a/b/' f.py",
        "sed -i.bak 's/a/b/' f.py",
        "sed -i '' 's/a/b/' f.py",
        "sed --in-place 's/a/b/' f.py",
        "sed -I '' 's/a/b/' f.py",
        "sed -I.bak 's/a/b/' f.py",
        "git apply --index fix.diff",
        "sed -ni 's/a/b/p' f.py",
        "cd app && sed -i 's/a/b/' f.py",
        "patch -p1 < fix.diff",
        "git apply fix.diff",
        "sed -i 's/a/b/' f.py && patch -p1 < fix.diff",
        "sudo sed -i 's/a/b/' f.py",
    ] {
        let capability = GroundingCapability::new();
        heard(&capability, "write", json!({"path": "f.py"}), OK).await;
        ran(&capability, "python3 f.py", 0).await;
        assert!(
            matches!(
                verdict(&capability, "It works now.").await,
                OutputVerdict::Accept
            ),
            "checked"
        );
        ran(&capability, command, 0).await;
        match verdict(&capability, "It works now.").await {
            OutputVerdict::Retry(text) => assert_eq!(text, UNVERIFIED_CHANGE, "{command}"),
            OutputVerdict::Accept => panic!("an in-place edit is unchecked: {command}"),
        }
    }
    // Not in place, or more than an edit: a run.
    for command in [
        "sed 's/a/b/' f.py",
        "sed -n 's/a/b/p' f.py > out.txt",
        "sed -i 's/a/b/' f.py && python3 f.py",
        "git status",
        "git diff",
        "patch --dry-run -p1 < fix.diff",
        "patch -p1 --dry-run < fix.diff",
        "git apply --check fix.diff",
        "git apply --stat fix.diff",
        "git apply --numstat fix.diff",
        "git apply --summary fix.diff",
        "patch -p1 < fix.diff && make",
    ] {
        let capability = GroundingCapability::new();
        heard(&capability, "write", json!({"path": "f.py"}), OK).await;
        ran(&capability, command, 0).await;
        assert!(
            matches!(
                verdict(&capability, "It works now.").await,
                OutputVerdict::Accept
            ),
            "{command}"
        );
    }
    // A clean-up after a passing run does not take the run back.
    for command in [
        "rm -f /tmp/x",
        "mkdir -p out",
        "touch done",
        "chmod +x run.sh",
        "cp a b",
        "mv a b",
    ] {
        let capability = GroundingCapability::new();
        heard(&capability, "write", json!({"path": "f.py"}), OK).await;
        ran(&capability, "python3 f.py", 0).await;
        ran(&capability, command, 0).await;
        assert!(
            matches!(
                verdict(&capability, "It works now.").await,
                OutputVerdict::Accept
            ),
            "{command}"
        );
    }
    // A line of only `cd`, `true` and `:` did nothing: not a run, not a change.
    let capability = GroundingCapability::new();
    heard(&capability, "write", json!({"path": "f.py"}), OK).await;
    ran(&capability, "cd app && true && :", 0).await;
    assert!(matches!(
        verdict(&capability, "It works now.").await,
        OutputVerdict::Retry(_)
    ));
    ran(&capability, "python3 f.py", 0).await;
    ran(&capability, "cd app", 0).await;
    ran(&capability, "true", 0).await;
    assert!(matches!(
        verdict(&capability, "It works now.").await,
        OutputVerdict::Accept
    ));
}

/// The build tools' wrapper scripts are the tool: a failed `./gradlew test` is
/// an outstanding failure that `echo ok` does not pass.
#[tokio::test]
async fn a_failed_gradle_wrapper_is_an_outstanding_failure() {
    for (failing, answer) in [
        ("./gradlew test", "gradle"),
        ("./mvnw test", "mvn"),
        ("timeout 60 pytest", "pytest"),
        ("npm run test:unit", "npm run test"),
    ] {
        let capability = GroundingCapability::new();
        ran(&capability, failing, 1).await;
        heard(&capability, "edit", json!({"path": "src.kt"}), OK).await;
        ran(&capability, "echo ok", 0).await;
        match verdict(&capability, "All tests pass.").await {
            OutputVerdict::Retry(text) => {
                assert_eq!(text, failed_check_changed_since(failing), "{failing}");
            }
            OutputVerdict::Accept => panic!("{failing} was not recognised as a check"),
        }
        // Its own tool passing it, through the same wrapper or not.
        let again = match answer {
            "gradle" => "gradle test",
            "mvn" => "./mvnw verify",
            "pytest" => "pytest -x",
            _ => "yarn test",
        };
        // `yarn test` is not `npm run test`: only a check of its kind answers.
        ran(&capability, again, 0).await;
        let accepted = matches!(
            verdict(&capability, "All tests pass.").await,
            OutputVerdict::Accept
        );
        assert_eq!(accepted, answer != "npm run test", "{failing} then {again}");
    }
}

/// A command that only mentions a runner (`cat Makefile`, `pip install
/// pytest-mock`) is not that runner: it neither passes nor replaces the failed
/// check, and a `grep -rn pytest src` that exits 1 is no failure of `pytest`.
#[tokio::test]
async fn a_command_that_only_mentions_a_runner_is_not_that_runner() {
    for command in [
        "pip install pytest-mock",
        "cat pytest.ini",
        "cat Makefile",
        "grep -rn pytest src",
        "echo pytest",
    ] {
        let capability = GroundingCapability::new();
        ran(&capability, "pytest", 1).await;
        ran(&capability, command, 0).await;
        match verdict(&capability, "The tests pass.").await {
            OutputVerdict::Retry(text) => {
                assert!(
                    text.contains("`pytest` failed with exit 1"),
                    "{command}: {text}"
                );
            }
            OutputVerdict::Accept => panic!("{command} passed the failed pytest"),
        }
        // With a change after it, the check is to run again.
        heard(&capability, "edit", json!({"path": "main.py"}), OK).await;
        match verdict(&capability, "The tests pass.").await {
            OutputVerdict::Retry(text) => {
                assert_eq!(text, failed_check_changed_since("pytest"), "{command}");
            }
            OutputVerdict::Accept => panic!("{command} passed the failed pytest"),
        }
    }
    // A failing line that mentions a runner is no failure of it.
    for command in [
        "grep -rn pytest src",
        "cat Makefile.bak",
        "ls cargo test",
        "echo \"just a note\"",
    ] {
        let capability = GroundingCapability::new();
        ran(&capability, command, 1).await;
        heard(&capability, "edit", json!({"path": "main.py"}), OK).await;
        ran(&capability, "pytest", 0).await;
        assert!(
            matches!(
                verdict(&capability, "The tests pass.").await,
                OutputVerdict::Accept
            ),
            "{command}"
        );
    }
}

/// A failed check stays the failure until a check of ITS KIND passes: the
/// runner phrases the command holds (`pytest`, `cargo test`, `make`) are its
/// kind, and a passing command answers only the phrases it holds itself.
#[tokio::test]
async fn a_failed_check_is_answered_only_by_a_check_of_its_kind() {
    // Another kind: a passing `cargo build` does not pass a failed `cargo test`.
    let capability = GroundingCapability::new();
    ran(&capability, "cargo test", 101).await;
    heard(&capability, "edit", json!({"path": "src.rs"}), OK).await;
    ran(&capability, "cargo build", 0).await;
    match verdict(&capability, "All tests pass.").await {
        OutputVerdict::Retry(text) => assert_eq!(text, failed_check_changed_since("cargo test")),
        OutputVerdict::Accept => panic!("a build is not the test"),
    }
    // Still the outstanding-failure check when the code did not change since:
    // the build is no answer.
    let capability = GroundingCapability::new();
    ran(&capability, "cargo test", 101).await;
    ran(&capability, "cargo build", 0).await;
    match verdict(&capability, "All tests pass.").await {
        OutputVerdict::Retry(text) => {
            assert!(text.contains("`cargo test` failed with exit"), "{text}");
        }
        OutputVerdict::Accept => panic!("the failure stands"),
    }
    ran(&capability, "cargo test", 0).await;
    assert!(matches!(
        verdict(&capability, "All tests pass.").await,
        OutputVerdict::Accept
    ));

    // The same kind in another spelling answers it.
    let capability = GroundingCapability::new();
    ran(&capability, "pytest -x", 1).await;
    heard(&capability, "edit", json!({"path": "main.py"}), OK).await;
    ran(&capability, "python -m pytest tests/", 0).await;
    assert!(matches!(
        verdict(&capability, "All tests pass.").await,
        OutputVerdict::Accept
    ));

    // A command of two kinds that failed needs both to pass.
    let capability = GroundingCapability::new();
    ran(&capability, "cargo build && cargo test", 101).await;
    heard(&capability, "edit", json!({"path": "src.rs"}), OK).await;
    ran(&capability, "cargo test", 0).await;
    match verdict(&capability, "All tests pass.").await {
        OutputVerdict::Retry(text) => assert_eq!(
            text,
            failed_check_changed_since("cargo build && cargo test")
        ),
        OutputVerdict::Accept => panic!("the build is still outstanding"),
    }
    ran(&capability, "cargo build && cargo test", 0).await;
    assert!(matches!(
        verdict(&capability, "All tests pass.").await,
        OutputVerdict::Accept
    ));
    // One kind at a time clears it as well.
    let capability = GroundingCapability::new();
    ran(&capability, "cargo build && cargo test", 101).await;
    heard(&capability, "edit", json!({"path": "src.rs"}), OK).await;
    ran(&capability, "cargo test", 0).await;
    ran(&capability, "cargo build", 0).await;
    assert!(matches!(
        verdict(&capability, "All tests pass.").await,
        OutputVerdict::Accept
    ));

    // `make test` and `make` hold the one phrase `make`, so the target is not
    // told apart: a passing `make` answers a failed `make test`.
    let capability = GroundingCapability::new();
    ran(&capability, "make test", 2).await;
    heard(&capability, "edit", json!({"path": "main.c"}), OK).await;
    ran(&capability, "make", 0).await;
    assert!(matches!(
        verdict(&capability, "It works now.").await,
        OutputVerdict::Accept
    ));

    // A passing command of no kind the failure holds, or of none at all, leaves
    // the failure and what changed since as they are; a new failure replaces it.
    let capability = GroundingCapability::new();
    ran(&capability, "cargo test", 101).await;
    ran(&capability, "python3 main.py", 0).await;
    heard(&capability, "edit", json!({"path": "src.rs"}), OK).await;
    ran(&capability, "pytest", 0).await;
    match verdict(&capability, "All tests pass.").await {
        OutputVerdict::Retry(text) => assert_eq!(text, failed_check_changed_since("cargo test")),
        OutputVerdict::Accept => panic!("pytest is not cargo test"),
    }
    ran(&capability, "pytest", 1).await;
    match verdict(&capability, "All tests pass.").await {
        OutputVerdict::Retry(text) => assert!(text.contains("`pytest` failed with exit"), "{text}"),
        OutputVerdict::Accept => panic!("the newest failure stands"),
    }
    ran(&capability, "pytest", 0).await;
    assert!(matches!(
        verdict(&capability, "All tests pass.").await,
        OutputVerdict::Accept
    ));
}
