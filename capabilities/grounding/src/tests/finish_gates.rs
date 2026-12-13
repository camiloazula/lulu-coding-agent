#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use capabilities_core::{FinishHooks, ToolGates, ToolResultHooks, TurnHooks};
use serde_json::json;

#[tokio::test]
async fn before_turn_resets_ledger() {
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    let mut result = r#"{"code":"ok"}"#.to_string();
    cap.after_tool(&ctx, "read", &json!({"path": "x.rs"}), &mut result)
        .await;
    assert_eq!(cap.lock().unchanged_reads(), vec!["x.rs"]);
    cap.before_turn(&ctx).await.unwrap();
    assert!(cap.lock().unchanged_reads().is_empty());
}

#[tokio::test]
async fn before_finish_bounces_fabricated_change() {
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    // did tool work this turn (a read) but claims a change with no write
    let mut rd = r#"{"code":"ok"}"#.to_string();
    cap.after_tool(&ctx, "read", &json!({"path": "x.rs"}), &mut rd)
        .await;
    assert!(matches!(
        cap.before_finish(&ctx, "I edited the file to fix the bug.")
            .await,
        OutputVerdict::Retry(_)
    ));
    // once a write is recorded, the same claim is accepted
    let mut r = r#"{"code":"ok"}"#.to_string();
    cap.after_tool(&ctx, "write", &json!({"path": "x.rs"}), &mut r)
        .await;
    assert!(matches!(
        cap.before_finish(&ctx, "I edited the file to fix the bug.")
            .await,
        OutputVerdict::Accept
    ));
}

/// A `write` of what the file already held is no change: the claim "I edited
/// the file" after it is as fabricated as after a read.
#[tokio::test]
async fn before_finish_bounces_a_change_claimed_after_an_unchanged_write() {
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    let mut unchanged = json!({
        "code": "ok",
        "summary": "UNCHANGED x.rs: it already has exactly this content",
        "data": {"path": "x.rs", "unchanged": true}
    })
    .to_string();
    cap.after_tool(&ctx, "write", &json!({"path": "x.rs"}), &mut unchanged)
        .await;
    assert!(matches!(
        cap.before_finish(&ctx, "I edited the file to fix the bug.")
            .await,
        OutputVerdict::Retry(_)
    ));
}

#[tokio::test]
async fn before_finish_skips_pure_recall_turn() {
    // No tool work this turn (e.g. a "what did you change?" follow-up that
    // truthfully describes a prior turn's edit) must NOT be bounced.
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    assert!(matches!(
        cap.before_finish(&ctx, "Earlier I edited the file; all tests pass.")
            .await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn before_finish_bounces_unverified_success() {
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    // changed code this turn (a write) and claims success, but nothing ran
    let mut wr = r#"{"code":"ok"}"#.to_string();
    cap.after_tool(&ctx, "write", &json!({"path": "x.rs"}), &mut wr)
        .await;
    assert!(matches!(
        cap.before_finish(&ctx, "All tests pass now.").await,
        OutputVerdict::Retry(_)
    ));
    // a failing test recorded → re-injects the diagnostic
    let mut r = r#"{"code":"ok","data":{"exit":1,"output":"FAILED: 1 test"}}"#.to_string();
    cap.after_tool(&ctx, "bash", &json!({"command": "cargo test"}), &mut r)
        .await;
    match cap.before_finish(&ctx, "All tests pass now.").await {
        OutputVerdict::Retry(msg) => assert!(msg.contains("FAILED: 1 test")),
        OutputVerdict::Accept => panic!("expected retry on failing test"),
    }
}

/// One tool call the capability hears about, as the run loop reports it.
async fn heard(cap: &GroundingCapability, tool: &str, args: Value, result: &str) {
    cap.after_tool(
        &CapabilityContext::detached(),
        tool,
        &args,
        &mut result.to_string(),
    )
    .await;
}

const OK: &str = r#"{"code":"ok"}"#;

/// A `bash` call that ran `command` and exited `exit`.
async fn ran(cap: &GroundingCapability, command: &str, exit: i32) {
    let result = json!({"code": "ok", "data": {"exit": exit, "output": "out"}}).to_string();
    heard(cap, "bash", json!({ "command": command }), &result).await;
}

async fn verdict(cap: &GroundingCapability, answer: &str) -> OutputVerdict {
    cap.before_finish(&CapabilityContext::detached(), answer)
        .await
}

/// [`verdict`] in the session of `ctx`.
async fn verdict_in(
    cap: &GroundingCapability,
    ctx: &CapabilityContext,
    answer: &str,
) -> OutputVerdict {
    cap.before_finish(ctx, answer).await
}

const R6A: &str = "You said it works, but nothing was run after your last change. Run it (the \
                   test, the build or the program) and say what the result was, or say in your \
                   answer that you did not verify it.";

/// The check the model ran is `python3 check.py`, which no list of runners
/// knows: any command that completed after the last change is a run. The
/// benchmark trial ran its check 48 times between three bounces.
#[tokio::test]
async fn it_works_is_accepted_after_any_command_ran_since_the_last_change() {
    for command in [
        "python3 check.py",
        "python3 benchmark.py 2>&1 | tail -5",
        "./run.sh",
        "node main.js",
        "cd app && go run .",
    ] {
        let cap = GroundingCapability::new();
        heard(&cap, "edit", json!({"path": "check.py"}), OK).await;
        ran(&cap, command, 0).await;
        assert!(
            matches!(verdict(&cap, "It works now.").await, OutputVerdict::Accept),
            "{command}"
        );
    }
    // Whatever the exit code: the model saw the result, and R6b is about the
    // known runners.
    let cap = GroundingCapability::new();
    heard(&cap, "write", json!({"path": "check.py"}), OK).await;
    ran(&cap, "python3 check.py", 1).await;
    assert!(matches!(
        verdict(&cap, "It works now.").await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn it_works_is_bounced_when_nothing_ran_after_the_last_change() {
    // Nothing ran at all, and the claim is not in the old list of phrases.
    for answer in [
        "The implementation is complete.",
        "The task is complete, the file is in place.",
        "All requirements are met.",
        "The tests passed successfully.",
        "It works now.",
    ] {
        let cap = GroundingCapability::new();
        heard(&cap, "write", json!({"path": "check.py"}), OK).await;
        match verdict(&cap, answer).await {
            OutputVerdict::Retry(text) => assert_eq!(text, R6A, "{answer}"),
            OutputVerdict::Accept => panic!("accepted: {answer}"),
        }
    }
    // A run, then another change: the run checked the code as it was.
    let cap = GroundingCapability::new();
    heard(&cap, "write", json!({"path": "check.py"}), OK).await;
    ran(&cap, "python3 check.py", 0).await;
    heard(&cap, "edit", json!({"path": "check.py"}), OK).await;
    match verdict(&cap, "It works now.").await {
        OutputVerdict::Retry(text) => assert_eq!(text, R6A),
        OutputVerdict::Accept => panic!("a change after the run is unchecked"),
    }
    // Run again: accepted.
    ran(&cap, "python3 check.py", 0).await;
    assert!(matches!(
        verdict(&cap, "It works now.").await,
        OutputVerdict::Accept
    ));
}

/// What does not count as a run: a call that gathered, one that never
/// completed, one that never started, a change that landed on nothing.
#[tokio::test]
async fn gathering_and_failed_dispatches_are_no_run() {
    let cap = GroundingCapability::new();
    heard(&cap, "write", json!({"path": "check.py"}), OK).await;
    // Gathering through the shell, and through the tools.
    for command in [
        "cat check.py",
        "ls -la",
        "grep -n main check.py | head",
        "cd app && cat check.py | head",
    ] {
        ran(&cap, command, 0).await;
    }
    heard(&cap, "read", json!({"path": "check.py"}), OK).await;
    heard(&cap, "text_search", json!({"pattern": "main"}), OK).await;
    // A denied call has no exit code; 126 and 127 never started the command.
    heard(
        &cap,
        "bash",
        json!({"command": "python3 check.py"}),
        r#"{"code":"error","error":"denied: not allowed"}"#,
    )
    .await;
    ran(&cap, "python3 check.py", 127).await;
    ran(&cap, "./check.sh", 126).await;
    assert!(matches!(
        verdict(&cap, "It works now.").await,
        OutputVerdict::Retry(_)
    ));
    // A `write` of what the file already held changed nothing: the run before
    // it still checks the file.
    let cap = GroundingCapability::new();
    heard(&cap, "write", json!({"path": "check.py"}), OK).await;
    ran(&cap, "python3 check.py", 0).await;
    let unchanged = json!({
        "code": "ok",
        "summary": "UNCHANGED check.py: it already has exactly this content",
        "data": {"path": "check.py", "unchanged": true}
    })
    .to_string();
    heard(&cap, "write", json!({"path": "check.py"}), &unchanged).await;
    assert!(matches!(
        verdict(&cap, "It works now.").await,
        OutputVerdict::Accept
    ));
    // A failed edit changed nothing either.
    heard(
        &cap,
        "edit",
        json!({"path": "check.py"}),
        r#"{"code":"error"}"#,
    )
    .await;
    assert!(matches!(
        verdict(&cap, "It works now.").await,
        OutputVerdict::Accept
    ));
}

/// A shell line that only writes a file is a change, not a run; one that runs
/// a program and sends its output to a file is a run.
#[tokio::test]
async fn a_shell_line_that_only_writes_a_file_is_a_change_not_a_run() {
    let cap = GroundingCapability::new();
    ran(&cap, "python3 check.py", 0).await;
    ran(&cap, "cat > check.py << 'EOF'\nprint('hi')\nEOF", 0).await;
    match verdict(&cap, "It works now.").await {
        OutputVerdict::Retry(text) => assert_eq!(text, R6A),
        OutputVerdict::Accept => panic!("the program was rewritten after its run"),
    }
    // The change made through a heredoc is a change even with no `write`.
    let cap = GroundingCapability::new();
    ran(&cap, "echo 'print(1)' > check.py", 0).await;
    assert!(matches!(
        verdict(&cap, "The implementation is complete.").await,
        OutputVerdict::Retry(_)
    ));
    ran(&cap, "python3 check.py > out.txt 2>&1", 0).await;
    assert!(matches!(
        verdict(&cap, "The implementation is complete.").await,
        OutputVerdict::Accept
    ));
    // `make` writing a log is a run.
    let cap = GroundingCapability::new();
    heard(&cap, "edit", json!({"path": "a.c"}), OK).await;
    ran(&cap, "make > build.log 2>&1", 0).await;
    assert!(matches!(
        verdict(&cap, "It works now.").await,
        OutputVerdict::Accept
    ));
    // A turn that changed nothing is never pestered for a run.
    let cap = GroundingCapability::new();
    heard(&cap, "read", json!({"path": "a.c"}), OK).await;
    assert!(matches!(
        verdict(&cap, "The task is complete.").await,
        OutputVerdict::Accept
    ));
}

/// The way out the bounce offers works: an answer that says it did not verify
/// makes no claim that nothing ran contradicts.
#[tokio::test]
async fn an_answer_that_says_it_did_not_verify_is_accepted() {
    let cap = GroundingCapability::new();
    heard(&cap, "write", json!({"path": "check.py"}), OK).await;
    for answer in [
        "The implementation is complete, but I did not run it.",
        "The task is complete once the tests pass; I haven't run them.",
        "It works now, though this is untested.",
    ] {
        assert!(
            matches!(verdict(&cap, answer).await, OutputVerdict::Accept),
            "{answer}"
        );
    }
    // The same sentence with no such word is bounced.
    assert!(matches!(
        verdict(&cap, "The task is complete once the tests pass.").await,
        OutputVerdict::Retry(_)
    ));
}

#[tokio::test]
async fn the_last_check_failing_is_told_with_its_command_and_diagnostic() {
    let cap = GroundingCapability::new();
    heard(&cap, "write", json!({"path": "a.rs"}), OK).await;
    let command = format!(
        "cd app && cargo test --workspace {}",
        "-- --nocapture ".repeat(8)
    );
    let result =
        json!({"code": "ok", "data": {"exit": 101, "output": "FAILED: 1 test"}}).to_string();
    heard(&cap, "bash", json!({ "command": command }), &result).await;
    let OutputVerdict::Retry(text) = verdict(&cap, "All tests pass now.").await else {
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
    heard(&cap, "edit", json!({"path": "a.rs"}), OK).await;
    match verdict(&cap, "All tests pass now.").await {
        OutputVerdict::Retry(text) => assert_eq!(text, r6c(&shown)),
        OutputVerdict::Accept => panic!("bounced"),
    }
}

/// The bounce for a failed check whose code changed after it (R6c).
fn r6c(cmd: &str) -> String {
    format!(
        "You said it works, but `{cmd}` failed and has not been run since your last change. Run \
         it again and say what the result was, or say in your answer that you did not verify it."
    )
}

/// The failing check is told even when no file was changed this turn (R6b
/// never depended on a change).
#[tokio::test]
async fn a_failed_check_is_told_without_any_change() {
    let cap = GroundingCapability::new();
    ran(&cap, "pytest -q", 1).await;
    let OutputVerdict::Retry(text) = verdict(&cap, "The tests pass.").await else {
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
    let cap = GroundingCapability::new();
    ran(&cap, "just verify", 127).await;
    let OutputVerdict::Retry(text) = verdict(&cap, "Here is my report.").await else {
        panic!("bounced");
    };
    assert_eq!(
        text,
        "`just verify` did not run (exit 127: the command was not found or could not start), \
         so it checked nothing. Run a check that exists and say what the result was, or say in \
         your answer that you did not verify it."
    );
    let cap = GroundingCapability::new();
    ran(&cap, "cargo test", 126).await;
    let OutputVerdict::Retry(text) = verdict(&cap, "Here is my report.").await else {
        panic!("bounced");
    };
    assert!(text.contains("(exit 126: the command was not found or could not start)"));
    // No exit code at all: the call never finished.
    let cap = GroundingCapability::new();
    heard(
        &cap,
        "bash",
        json!({"command": "cargo test"}),
        r#"{"code":"ok","data":{"output":"x"}}"#,
    )
    .await;
    let OutputVerdict::Retry(text) = verdict(&cap, "Here is my report.").await else {
        panic!("bounced");
    };
    assert_eq!(text, DID_NOT_FINISH);
    // So is a call that was denied.
    let cap = GroundingCapability::new();
    heard(
        &cap,
        "bash",
        json!({"command": "cargo test"}),
        r#"{"code":"error","error":"denied: needs approval"}"#,
    )
    .await;
    let OutputVerdict::Retry(text) = verdict(&cap, "Here is my report.").await else {
        panic!("bounced");
    };
    assert_eq!(text, DID_NOT_FINISH);
}

const DID_NOT_FINISH: &str = "`cargo test` did not finish (it was denied, timed out or could not \
                              start), so it checked nothing. Run a check that can finish and say \
                              what the result was, or say in your answer that you did not verify \
                              it.";

/// An answer that says it did not verify makes no claim R9 contradicts, as it
/// makes none for R6a.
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
        let cap = GroundingCapability::new();
        match exit {
            Some(code) => ran(&cap, "cargo test", code).await,
            None => {
                heard(
                    &cap,
                    "bash",
                    json!({"command": "cargo test"}),
                    r#"{"code":"error","error":"denied: needs approval"}"#,
                )
                .await;
            }
        }
        assert!(
            matches!(verdict(&cap, answer).await, OutputVerdict::Accept),
            "{answer}"
        );
        // The same turn, answered with no such word, is bounced.
        assert!(matches!(
            verdict(&cap, "It is done.").await,
            OutputVerdict::Retry(_)
        ));
    }
}

/// A line that starts with an inspection program and goes on to run another is
/// a run: `Unknown` is not gathering for R6a.
#[tokio::test]
async fn a_line_that_reads_then_runs_something_is_a_run() {
    for command in [
        "cat input.txt | python3 main.py",
        "ls && cargo test",
        "head -3 data.csv && ./run.sh",
        "cd app && ls && pytest",
    ] {
        let cap = GroundingCapability::new();
        heard(&cap, "edit", json!({"path": "main.py"}), OK).await;
        ran(&cap, command, 0).await;
        assert!(
            matches!(verdict(&cap, "It works now.").await, OutputVerdict::Accept),
            "{command}"
        );
    }
    // A line that only reads is not.
    let cap = GroundingCapability::new();
    heard(&cap, "edit", json!({"path": "main.py"}), OK).await;
    ran(&cap, "cat main.py | head -5", 0).await;
    assert!(matches!(
        verdict(&cap, "It works now.").await,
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
        let cap = GroundingCapability::new();
        heard(&cap, "write", json!({"path": "f.py"}), OK).await;
        ran(&cap, "python3 f.py", 0).await;
        assert!(
            matches!(verdict(&cap, "It works now.").await, OutputVerdict::Accept),
            "checked"
        );
        ran(&cap, command, 0).await;
        match verdict(&cap, "It works now.").await {
            OutputVerdict::Retry(text) => assert_eq!(text, R6A, "{command}"),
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
        let cap = GroundingCapability::new();
        heard(&cap, "write", json!({"path": "f.py"}), OK).await;
        ran(&cap, command, 0).await;
        assert!(
            matches!(verdict(&cap, "It works now.").await, OutputVerdict::Accept),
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
        let cap = GroundingCapability::new();
        heard(&cap, "write", json!({"path": "f.py"}), OK).await;
        ran(&cap, "python3 f.py", 0).await;
        ran(&cap, command, 0).await;
        assert!(
            matches!(verdict(&cap, "It works now.").await, OutputVerdict::Accept),
            "{command}"
        );
    }
    // A line of only `cd`, `true` and `:` did nothing: not a run, not a change.
    let cap = GroundingCapability::new();
    heard(&cap, "write", json!({"path": "f.py"}), OK).await;
    ran(&cap, "cd app && true && :", 0).await;
    assert!(matches!(
        verdict(&cap, "It works now.").await,
        OutputVerdict::Retry(_)
    ));
    ran(&cap, "python3 f.py", 0).await;
    ran(&cap, "cd app", 0).await;
    ran(&cap, "true", 0).await;
    assert!(matches!(
        verdict(&cap, "It works now.").await,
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
        let cap = GroundingCapability::new();
        ran(&cap, failing, 1).await;
        heard(&cap, "edit", json!({"path": "src.kt"}), OK).await;
        ran(&cap, "echo ok", 0).await;
        match verdict(&cap, "All tests pass.").await {
            OutputVerdict::Retry(text) => assert_eq!(text, r6c(failing), "{failing}"),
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
        ran(&cap, again, 0).await;
        let accepted = matches!(
            verdict(&cap, "All tests pass.").await,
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
        let cap = GroundingCapability::new();
        ran(&cap, "pytest", 1).await;
        ran(&cap, command, 0).await;
        match verdict(&cap, "The tests pass.").await {
            OutputVerdict::Retry(text) => {
                assert!(
                    text.contains("`pytest` failed with exit 1"),
                    "{command}: {text}"
                );
            }
            OutputVerdict::Accept => panic!("{command} passed the failed pytest"),
        }
        // With a change after it, the check is to run again.
        heard(&cap, "edit", json!({"path": "main.py"}), OK).await;
        match verdict(&cap, "The tests pass.").await {
            OutputVerdict::Retry(text) => assert_eq!(text, r6c("pytest"), "{command}"),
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
        let cap = GroundingCapability::new();
        ran(&cap, command, 1).await;
        heard(&cap, "edit", json!({"path": "main.py"}), OK).await;
        ran(&cap, "pytest", 0).await;
        assert!(
            matches!(
                verdict(&cap, "The tests pass.").await,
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
    let cap = GroundingCapability::new();
    ran(&cap, "cargo test", 101).await;
    heard(&cap, "edit", json!({"path": "src.rs"}), OK).await;
    ran(&cap, "cargo build", 0).await;
    match verdict(&cap, "All tests pass.").await {
        OutputVerdict::Retry(text) => assert_eq!(text, r6c("cargo test")),
        OutputVerdict::Accept => panic!("a build is not the test"),
    }
    // Still R6b when the code did not change since: the build is no answer.
    let cap = GroundingCapability::new();
    ran(&cap, "cargo test", 101).await;
    ran(&cap, "cargo build", 0).await;
    match verdict(&cap, "All tests pass.").await {
        OutputVerdict::Retry(text) => {
            assert!(text.contains("`cargo test` failed with exit"), "{text}");
        }
        OutputVerdict::Accept => panic!("the failure stands"),
    }
    ran(&cap, "cargo test", 0).await;
    assert!(matches!(
        verdict(&cap, "All tests pass.").await,
        OutputVerdict::Accept
    ));

    // The same kind in another spelling answers it.
    let cap = GroundingCapability::new();
    ran(&cap, "pytest -x", 1).await;
    heard(&cap, "edit", json!({"path": "main.py"}), OK).await;
    ran(&cap, "python -m pytest tests/", 0).await;
    assert!(matches!(
        verdict(&cap, "All tests pass.").await,
        OutputVerdict::Accept
    ));

    // A command of two kinds that failed needs both to pass.
    let cap = GroundingCapability::new();
    ran(&cap, "cargo build && cargo test", 101).await;
    heard(&cap, "edit", json!({"path": "src.rs"}), OK).await;
    ran(&cap, "cargo test", 0).await;
    match verdict(&cap, "All tests pass.").await {
        OutputVerdict::Retry(text) => assert_eq!(text, r6c("cargo build && cargo test")),
        OutputVerdict::Accept => panic!("the build is still outstanding"),
    }
    ran(&cap, "cargo build && cargo test", 0).await;
    assert!(matches!(
        verdict(&cap, "All tests pass.").await,
        OutputVerdict::Accept
    ));
    // One kind at a time clears it as well.
    let cap = GroundingCapability::new();
    ran(&cap, "cargo build && cargo test", 101).await;
    heard(&cap, "edit", json!({"path": "src.rs"}), OK).await;
    ran(&cap, "cargo test", 0).await;
    ran(&cap, "cargo build", 0).await;
    assert!(matches!(
        verdict(&cap, "All tests pass.").await,
        OutputVerdict::Accept
    ));

    // `make test` and `make` hold the one phrase `make`, so the target is not
    // told apart: a passing `make` answers a failed `make test`.
    let cap = GroundingCapability::new();
    ran(&cap, "make test", 2).await;
    heard(&cap, "edit", json!({"path": "main.c"}), OK).await;
    ran(&cap, "make", 0).await;
    assert!(matches!(
        verdict(&cap, "It works now.").await,
        OutputVerdict::Accept
    ));

    // A passing command of no kind the failure holds, or of none at all, leaves
    // the failure and what changed since as they are; a new failure replaces it.
    let cap = GroundingCapability::new();
    ran(&cap, "cargo test", 101).await;
    ran(&cap, "python3 main.py", 0).await;
    heard(&cap, "edit", json!({"path": "src.rs"}), OK).await;
    ran(&cap, "pytest", 0).await;
    match verdict(&cap, "All tests pass.").await {
        OutputVerdict::Retry(text) => assert_eq!(text, r6c("cargo test")),
        OutputVerdict::Accept => panic!("pytest is not cargo test"),
    }
    ran(&cap, "pytest", 1).await;
    match verdict(&cap, "All tests pass.").await {
        OutputVerdict::Retry(text) => assert!(text.contains("`pytest` failed with exit"), "{text}"),
        OutputVerdict::Accept => panic!("the newest failure stands"),
    }
    ran(&cap, "pytest", 0).await;
    assert!(matches!(
        verdict(&cap, "All tests pass.").await,
        OutputVerdict::Accept
    ));
}

/// R6b is about the code the check ran on: a failure of code that was changed
/// since says nothing about it now, and R6c asks for that check to run again.
#[tokio::test]
async fn a_failure_of_code_that_has_since_changed_is_not_told() {
    // fails, edit, another command that works: no other command passes a failed
    // check, so R6c bounces it, though R6a would see a run.
    for command in ["echo ok", "python3 main.py"] {
        let cap = GroundingCapability::new();
        ran(&cap, "pytest", 1).await;
        heard(&cap, "edit", json!({"path": "main.py"}), OK).await;
        ran(&cap, command, 0).await;
        match verdict(&cap, "All tests pass.").await {
            OutputVerdict::Retry(text) => assert_eq!(text, r6c("pytest"), "{command}"),
            OutputVerdict::Accept => panic!("accepted after {command}"),
        }
        // The same answer goes through once the check passes.
        ran(&cap, "pytest", 0).await;
        assert!(
            matches!(
                verdict(&cap, "All tests pass.").await,
                OutputVerdict::Accept
            ),
            "{command}"
        );
    }
    // fails, edit, pytest passes, tests pass: accepted.
    let cap = GroundingCapability::new();
    ran(&cap, "pytest", 1).await;
    heard(&cap, "edit", json!({"path": "main.py"}), OK).await;
    ran(&cap, "pytest", 0).await;
    assert!(matches!(
        verdict(&cap, "The tests pass.").await,
        OutputVerdict::Accept
    ));
    // fails, edit, an answer that says the tests were not run again: accepted.
    let cap = GroundingCapability::new();
    ran(&cap, "pytest", 1).await;
    heard(&cap, "edit", json!({"path": "main.py"}), OK).await;
    assert!(matches!(
        verdict(&cap, "It works now; I did not run the tests again.").await,
        OutputVerdict::Accept
    ));
    // fails, no change: R6b.
    let cap = GroundingCapability::new();
    ran(&cap, "pytest", 1).await;
    match verdict(&cap, "The tests pass.").await {
        OutputVerdict::Retry(text) => assert!(text.contains("failed with exit 1"), "{text}"),
        OutputVerdict::Accept => panic!("the failure stands"),
    }
    // fails, edit, fails again: R6b, the last check is the failure.
    let cap = GroundingCapability::new();
    ran(&cap, "pytest", 1).await;
    heard(&cap, "edit", json!({"path": "main.py"}), OK).await;
    ran(&cap, "pytest", 1).await;
    match verdict(&cap, "The tests pass.").await {
        OutputVerdict::Retry(text) => assert!(text.contains("failed with exit 1"), "{text}"),
        OutputVerdict::Accept => panic!("the failure stands"),
    }
    // A change through the shell is a change too: R6c, until the check passes.
    let cap = GroundingCapability::new();
    ran(&cap, "pytest", 1).await;
    ran(&cap, "sed -i 's/a/b/' main.py", 0).await;
    ran(&cap, "python3 main.py", 0).await;
    match verdict(&cap, "It works now.").await {
        OutputVerdict::Retry(text) => assert_eq!(text, r6c("pytest")),
        OutputVerdict::Accept => panic!("the check has not run again"),
    }
    ran(&cap, "pytest", 0).await;
    assert!(matches!(
        verdict(&cap, "It works now.").await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn before_finish_bounces_command_not_found_verify() {
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    let mut r =
        r#"{"code":"ok","data":{"exit":127,"output":"zsh: command not found: just"}}"#.to_string();
    cap.after_tool(&ctx, "bash", &json!({"command": "just verify"}), &mut r)
        .await;
    // bounces even though the answer makes NO success claim at all — that's
    // the exact bug this rule fixes (R6 alone would not catch it).
    match cap.before_finish(&ctx, "Here is my report.").await {
        OutputVerdict::Retry(msg) => assert!(msg.contains("127")),
        OutputVerdict::Accept => panic!("expected retry on unexecuted verify command"),
    }
}

#[tokio::test]
async fn before_finish_accepts_after_real_verify_replaces_failed_dispatch() {
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    let mut r =
        r#"{"code":"ok","data":{"exit":127,"output":"zsh: command not found: just"}}"#.to_string();
    cap.after_tool(&ctx, "bash", &json!({"command": "just verify"}), &mut r)
        .await;
    assert!(matches!(
        cap.before_finish(&ctx, "Here is my report.").await,
        OutputVerdict::Retry(_)
    ));
    // a fresh, successful verify-like command replaces last_verify, clearing
    // the block.
    let mut r2 = r#"{"code":"ok","data":{"exit":0,"output":""}}"#.to_string();
    cap.after_tool(&ctx, "bash", &json!({"command": "cargo test"}), &mut r2)
        .await;
    assert!(matches!(
        cap.before_finish(&ctx, "Here is my report.").await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn before_finish_does_not_bounce_without_any_verify_command() {
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    // R9 must never fire when no verify-like command ran this turn at all.
    assert!(matches!(
        cap.before_finish(&ctx, "Here is my report.").await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn before_finish_bounces_search_contradicted_zero_claim() {
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    let mut r = r#"{"code":"ok","data":{"count":344,"hits":[],"files_scanned":10}}"#.to_string();
    cap.after_tool(&ctx, "text_search", &json!({"pattern": "unwrap("}), &mut r)
        .await;
    match cap
        .before_finish(&ctx, "I found 0 unwrap() calls in the codebase.")
        .await
    {
        OutputVerdict::Retry(msg) => assert!(msg.contains("344")),
        OutputVerdict::Accept => panic!("expected retry on contradicted zero claim"),
    }
}

#[tokio::test]
async fn before_finish_accepts_a_true_zero_search_result() {
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    // the search genuinely found nothing — reporting 0 is correct, not a
    // contradiction, so R10 must not fire.
    let mut r = r#"{"code":"ok","data":{"count":0,"hits":[],"files_scanned":10}}"#.to_string();
    cap.after_tool(&ctx, "text_search", &json!({"pattern": "dbg!("}), &mut r)
        .await;
    assert!(matches!(
        cap.before_finish(&ctx, "0 dbg!() calls found.").await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn before_finish_accepts_an_unrelated_zero_claim_in_a_different_sentence() {
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    let mut r = r#"{"code":"ok","data":{"count":5,"hits":[],"files_scanned":3}}"#.to_string();
    cap.after_tool(&ctx, "text_search", &json!({"pattern": "unwrap("}), &mut r)
        .await;
    // the zero-claim is about a DIFFERENT pattern in a separate sentence, so
    // it must not be blamed on unwrap('s nonzero hits.
    assert!(matches!(
        cap.before_finish(
            &ctx,
            "Found 5 unwrap() calls. Separately, 0 SQL injection issues were found."
        )
        .await,
        OutputVerdict::Accept
    ));
}

/// Grounding after one `tool` search for `pattern` that found `count` hits,
/// `truncated` when it stopped at its limit.
async fn searched(tool: &str, pattern: &str, count: usize, truncated: bool) -> GroundingCapability {
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    let mut r = json!({
        "code": "ok",
        "data": {"count": count, "truncated": truncated, "hits": [], "files_scanned": 4}
    })
    .to_string();
    cap.after_tool(&ctx, tool, &json!({"pattern": pattern}), &mut r)
        .await;
    cap
}

#[tokio::test]
async fn before_finish_bounces_a_fabricated_nonzero_count() {
    let cap = searched("text_search", "needle", 3, false).await;
    let ctx = CapabilityContext::detached();
    match cap
        .before_finish(&ctx, "I found 12 matches of `needle` in the workspace.")
        .await
    {
        OutputVerdict::Retry(msg) => {
            assert!(msg.contains("12"), "{msg}");
            assert!(msg.contains("found 3 hit(s)"), "{msg}");
        }
        OutputVerdict::Accept => panic!("expected retry on a fabricated count"),
    }
}

#[tokio::test]
async fn before_finish_accepts_the_real_nonzero_count() {
    let cap = searched("text_search", "needle", 3, false).await;
    let ctx = CapabilityContext::detached();
    for answer in [
        "`needle` appears 3 times.",
        "There are 3 matches for needle, on line 12 and line 40.",
        "The first 2 hits for needle are in src/lib.rs; 3 needle occurrences in all.",
    ] {
        assert!(
            matches!(cap.before_finish(&ctx, answer).await, OutputVerdict::Accept),
            "{answer}"
        );
    }
}

#[tokio::test]
async fn before_finish_takes_a_capped_count_as_a_floor() {
    // The search stopped at its limit of 200: the total is at least 200, so
    // a larger claim may be true, and a smaller one cannot be.
    let cap = searched("text_search", "unwrap(", 200, true).await;
    let ctx = CapabilityContext::detached();
    assert!(matches!(
        cap.before_finish(&ctx, "There are 344 unwrap( calls.")
            .await,
        OutputVerdict::Accept
    ));
    assert!(matches!(
        cap.before_finish(&ctx, "There are 150 unwrap( calls.")
            .await,
        OutputVerdict::Retry(_)
    ));
}

/// `ast_search` counts are checked like `text_search` ones: a complete
/// structural search that found 3 contradicts a claim of 12.
#[tokio::test]
async fn before_finish_bounces_an_inflated_ast_search_count() {
    let cap = searched("ast_search", "fn $NAME() {}", 3, false).await;
    let ctx = CapabilityContext::detached();
    match cap
        .before_finish(
            &ctx,
            "There are 12 matches of `fn $NAME() {}` in the crate.",
        )
        .await
    {
        OutputVerdict::Retry(msg) => {
            assert!(msg.contains("12"), "{msg}");
            assert!(msg.contains("found 3 hit(s)"), "{msg}");
        }
        OutputVerdict::Accept => panic!("expected retry on an inflated ast_search count"),
    }
}

/// An `ast_search` that stopped at its limit gives a floor, not a total, so a
/// larger claim may be true.
#[tokio::test]
async fn before_finish_takes_a_capped_ast_search_count_as_a_floor() {
    let cap = searched("ast_search", "fn $NAME() {}", 50, true).await;
    let ctx = CapabilityContext::detached();
    assert!(matches!(
        cap.before_finish(
            &ctx,
            "There are 120 matches of `fn $NAME() {}` in the crate."
        )
        .await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn before_finish_does_not_read_ten_as_zero() {
    let cap = searched("text_search", "unwrap(", 10, false).await;
    let ctx = CapabilityContext::detached();
    assert!(matches!(
        cap.before_finish(&ctx, "Found 10 unwrap( calls in the crate.")
            .await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn before_finish_refuses_truncated_answer() {
    let cap = GroundingCapability::new();
    let mut ctx = CapabilityContext::detached();
    ctx.run.stop_reason = Some(StopReason::MaxTokens);
    assert!(matches!(
        cap.before_finish(&ctx, "Here is the answer.").await,
        OutputVerdict::Retry(_)
    ));
}

#[tokio::test]
async fn before_tool_blocks_edit_without_read() {
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    let mut args = json!({"path": "definitely/not/read.rs", "old_str": "a", "new_str": "b"});
    // never read → denied
    assert!(matches!(
        cap.before_tool(&ctx, "edit", false, &mut args).await,
        ToolGate::Deny { .. }
    ));
    // a non-edit tool is never gated here
    let mut bargs = json!({"command": "ls"});
    assert!(matches!(
        cap.before_tool(&ctx, "bash", false, &mut bargs).await,
        ToolGate::Proceed
    ));
}

#[tokio::test]
async fn before_tool_blocks_editing_existing_test_file() {
    // Use this very source file's sibling test path shape: a path under a
    // `/tests/` segment that EXISTS would be blocked. We assert the pure
    // heuristic instead (existence is environment-dependent).
    assert!(is_test_path("sdk/foo/tests/it.rs"));
}

#[tokio::test]
async fn after_tool_records_shell_views_the_model_saw_whole() {
    let cap = GroundingCapability::new();
    let mut ctx = CapabilityContext::detached();
    // A tiny window: the offload budget clamps to its 1000-char floor.
    ctx.model.limits = model::ModelLimits::with_window(1, model::LimitSource::Engine);
    // A command longer than the ledger's 200-char target cap: the view keeps
    // it whole, so a spill path at its end still matches.
    let command = format!("cd {} && head -5 call-r11.txt", "d/".repeat(120));
    let small = json!({"code": "ok", "data": {"exit": 0, "output": "seen line"}}).to_string();
    cap.after_tool(
        &ctx,
        "bash",
        &json!({"command": command}),
        &mut small.clone(),
    )
    .await;
    let big = json!({"code": "ok", "data": {"exit": 0, "output": "x".repeat(2000)}}).to_string();
    cap.after_tool(
        &ctx,
        "bash",
        &json!({"command": "cat big.txt"}),
        &mut big.clone(),
    )
    .await;

    let views = cap.lock().shell_views.clone();
    assert_eq!(views.len(), 1, "an offloaded result is not credited");
    assert_eq!(views[0].command, command);
    assert_eq!(views[0].evidence, vec!["seen line".to_string()]);
}

/// A `bash` call that ran `command` and printed `output`, `clamped` when the
/// run loop cut the middle out of it.
async fn printed(cap: &GroundingCapability, command: &str, output: &str, clamped: bool) {
    let result = json!({
        "code": if clamped { "truncated" } else { "ok" },
        "data": {"exit": 0, "output": output, "truncated": clamped}
    })
    .to_string();
    heard(cap, "bash", json!({ "command": command }), &result).await;
}

fn is_retry(verdict: &OutputVerdict) -> bool {
    matches!(verdict, OutputVerdict::Retry(_))
}

/// A count claimed from a `grep -c` or a `grep -rn | wc -l` is held to what
/// that line printed, as a claim from a `text_search` is.
#[tokio::test]
async fn r10_holds_a_count_to_what_a_shell_search_printed() {
    let cap = GroundingCapability::new();
    printed(&cap, "grep -c TODO src/a.rs", "3", false).await;
    match verdict(&cap, "There are 12 todo matches in `src/a.rs`.").await {
        OutputVerdict::Retry(msg) => assert!(msg.contains("found 3 hit(s)"), "{msg}"),
        OutputVerdict::Accept => panic!("expected a bounce on a count the grep contradicts"),
    }
    assert!(!is_retry(
        &verdict(&cap, "There are 3 todo matches in `src/a.rs`.").await
    ));

    // Listed matches, behind a `cd` and a banner, and counted by `wc -l`.
    let cap = GroundingCapability::new();
    printed(
        &cap,
        "cd /ws && echo \"=== todo ===\" && grep -rn TODO src",
        "=== todo ===\nsrc/a.rs:4:// TODO a\nsrc/b.rs:9:// TODO b",
        false,
    )
    .await;
    assert!(is_retry(&verdict(&cap, "I found 7 todo comments.").await));
    assert!(!is_retry(&verdict(&cap, "I found 2 todo comments.").await));
    let cap = GroundingCapability::new();
    printed(&cap, "grep -rn TODO src | wc -l", "14", false).await;
    assert!(is_retry(&verdict(&cap, "I found 3 todo comments.").await));
    assert!(!is_retry(&verdict(&cap, "I found 14 todo comments.").await));
    // `rg` is a search too.
    let cap = GroundingCapability::new();
    printed(&cap, "rg -n TODO src", "src/a.rs:4:// TODO a", false).await;
    assert!(is_retry(&verdict(&cap, "I found 5 todo comments.").await));
}

/// `grep -rn TODO src nothere 2>/dev/null | wc -l` printed `0` and its search
/// failed (exit 2): the count is of a search that did not run through, so it
/// proves nothing.
#[tokio::test]
async fn r10_takes_no_count_from_a_search_that_failed_behind_its_pipe() {
    let command = "grep -rn TODO src nothere 2>/dev/null | wc -l";
    let cap = GroundingCapability::new();
    printed(&cap, command, "0", false).await;
    assert!(is_retry(&verdict(&cap, "I found 3 todo comments.").await));
    let cap = GroundingCapability::new();
    let result = json!({
        "code": "ok",
        "data": {"exit": 0, "output": "0", "truncated": false, "pipe_status": [2, 0]}
    })
    .to_string();
    heard(&cap, "bash", json!({ "command": command }), &result).await;
    assert!(!is_retry(&verdict(&cap, "I found 3 todo comments.").await));
}

/// Output that stopped at `| head -N` is a floor: it contradicts a smaller
/// claim and never a larger one, and a zero for a word it does not show is not
/// proven by it.
#[tokio::test]
async fn r10_takes_a_shell_search_cut_by_head_as_a_floor() {
    let lines = "src/a.rs:1:// TODO a\nsrc/a.rs:2:// TODO b\nsrc/a.rs:3:// TODO c";
    let cap = GroundingCapability::new();
    printed(&cap, "grep -rn TODO src | head -3", lines, false).await;
    assert!(!is_retry(
        &verdict(&cap, "There are 41 todo comments in total.").await
    ));
    assert!(is_retry(
        &verdict(&cap, "There are 2 todo comments in total.").await
    ));

    // The same with the middle of the output clamped by the run loop.
    let cap = GroundingCapability::new();
    printed(&cap, "grep -rn TODO src", lines, true).await;
    assert!(!is_retry(
        &verdict(&cap, "There are 41 todo comments in total.").await
    ));

    // An alternation cut by `head`: what shows no `fixme` says nothing of the
    // rest, so a zero for `fixme` is a claim with no proof, unless it says it was cut.
    let cap = GroundingCapability::new();
    printed(&cap, "grep -rn 'todo\\|fixme' src | head -3", lines, false).await;
    match verdict(&cap, "There are zero fixme comments.").await {
        OutputVerdict::Retry(msg) => assert!(msg.contains("only part of its matches"), "{msg}"),
        OutputVerdict::Accept => panic!("expected a bounce on a zero from a cut output"),
    }
    assert!(!is_retry(
        &verdict(&cap, "The first 3 lines show zero fixme comments.").await
    ));
    assert!(!is_retry(
        &verdict(&cap, "I did not search for fixme.").await
    ));

    // The same alternation whose output was not cut: the zero is real.
    let cap = GroundingCapability::new();
    printed(&cap, "grep -rn 'todo\\|fixme' src", lines, false).await;
    assert!(!is_retry(
        &verdict(&cap, "There are zero fixme comments.").await
    ));
}

/// A grep for a common word is no claim about a test run: "All 14 tests
/// passed" after `grep -rn test src | head -20` is not a count of that grep's
/// hits. A sentence that quotes the pattern as code is held to it still.
#[tokio::test]
async fn r10_does_not_hold_a_test_run_to_a_shell_grep_for_test() {
    let lines = "src/a.rs:1:fn test_a\nsrc/a.rs:2:fn test_b\nsrc/a.rs:3:fn test_c";
    let cap = GroundingCapability::new();
    printed(&cap, "grep -rn test src | head -20", lines, false).await;
    for answer in [
        "All 14 tests passed.",
        "0 tests failed.",
        "There are 14 test files.",
    ] {
        assert!(!is_retry(&verdict(&cap, answer).await), "{answer}");
    }
    // Quoted as code, the sentence is about the search.
    assert!(is_retry(
        &verdict(&cap, "I found 9 matches for `test`.").await
    ));
    // A pattern that is a word of its own is held when the sentence names it.
    let cap = GroundingCapability::new();
    printed(&cap, "grep -rn unwrap src", "src/a.rs:4:x.unwrap()", false).await;
    assert!(is_retry(&verdict(&cap, "I found 5 unwrap matches.").await));
    assert!(!is_retry(
        &verdict(&cap, "I found 5 unwraps in total.").await
    ));
}

/// A line this does not read (a second search, a filter, a regex pattern) is
/// never a contradicted one.
#[tokio::test]
async fn r10_leaves_a_shell_line_it_cannot_read_alone() {
    for command in [
        "grep -rn TODO src | sort | uniq -c",
        "grep -rn 'TODO.*x' src",
        "grep -rn TODO src && grep -rn FIXME src",
        "grep -rnv TODO src",
    ] {
        let cap = GroundingCapability::new();
        printed(&cap, command, "src/a.rs:4:// TODO a", false).await;
        assert!(
            !is_retry(&verdict(&cap, "I found 9 todo comments.").await),
            "{command}"
        );
    }
}

/// The result of a `read` of `path`, as the io tool says it: its lines, and
/// the ranges it holds.
fn read_of(path: &str, total: usize, ranges: &[(usize, usize)]) -> String {
    let last = ranges.last().map_or(0, |range| range.1);
    json!({
        "code": if ranges.len() > 1 { "truncated" } else { "ok" },
        "summary": format!("{path}: {total} lines"),
        "data": {
            "path": path,
            "lines": total,
            "excerpt_range": [1, last.max(1)],
            "excerpt_ranges": ranges,
        }
    })
    .to_string()
}

async fn read_in(cap: &GroundingCapability, path: &str, total: usize, ranges: &[(usize, usize)]) {
    heard(
        cap,
        "read",
        json!({ "path": path }),
        &read_of(path, total, ranges),
    )
    .await;
}

/// The answer of the audited session: "in full" after head-and-tail reads.
#[tokio::test]
async fn r13_bounces_a_whole_read_claimed_after_a_partial_one() {
    let cap = GroundingCapability::new();
    read_in(&cap, "AGENTS.md", 40, &[(1, 40)]).await;
    read_in(&cap, "Cargo.toml", 263, &[(1, 100), (214, 263)]).await;
    for answer in [
        "I read Cargo.toml in full: it lists the workspace members.",
        "Yes, I looked at every file, file by file.",
        "I went through all the files line by line.",
    ] {
        cap.lock().coverage_bounced = false;
        match verdict(&cap, answer).await {
            OutputVerdict::Retry(msg) => {
                assert!(
                    msg.contains(
                        "`Cargo.toml` (read lines 1-100, 214-263 of 263; not read: 101-213)"
                    ),
                    "{answer}: {msg}"
                );
                assert!(!msg.contains("AGENTS.md"), "{answer}: {msg}");
            }
            OutputVerdict::Accept => panic!("expected a bounce: {answer}"),
        }
    }
    // Once a turn: the answer that still says it is let through.
    cap.lock().coverage_bounced = false;
    assert!(matches!(
        verdict(&cap, "I read Cargo.toml in full.").await,
        OutputVerdict::Retry(_)
    ));
    assert!(matches!(
        verdict(&cap, "I read Cargo.toml in full.").await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn r13_accepts_a_whole_read_a_disclosure_and_a_denial() {
    let cap = GroundingCapability::new();
    read_in(&cap, "AGENTS.md", 40, &[(1, 40)]).await;
    read_in(&cap, "Cargo.toml", 263, &[(1, 100), (214, 263)]).await;
    for answer in [
        // The file it names was read whole.
        "I read AGENTS.md in full.",
        // It says what it saw.
        "I read the first 100 lines of Cargo.toml and its last 50, not the middle.",
        "I did not read every file in full; Cargo.toml was read in part.",
        "I only skimmed Cargo.toml.",
        // Not a claim of reading files.
        "The test output was shown in full.",
        "Cargo.toml lists the members of the workspace.",
    ] {
        assert!(
            !is_retry(&verdict(&cap, answer).await),
            "no bounce expected: {answer}"
        );
    }
    // Two ranged reads that add up to the whole file are a whole read.
    let cap = GroundingCapability::new();
    read_in(&cap, "lib.rs", 90, &[(1, 50)]).await;
    read_in(&cap, "lib.rs", 90, &[(51, 90)]).await;
    assert!(!is_retry(&verdict(&cap, "I read lib.rs in full.").await));
}

/// The note `finish_note` adds under `answer`.
async fn note_for(cap: &GroundingCapability, answer: &str) -> Option<String> {
    cap.finish_note(&CapabilityContext::detached(), answer)
        .await
}

/// The bounce names the lines of each file that were not read, and what to do.
#[tokio::test]
async fn r13_names_the_lines_that_were_not_read() {
    let cap = GroundingCapability::new();
    read_in(
        &cap,
        "policy.rs",
        1641,
        &[(1, 291), (382, 450), (1592, 1641)],
    )
    .await;
    let OutputVerdict::Retry(msg) = verdict(
        &cap,
        "I've now read all the security-relevant files in depth.",
    )
    .await
    else {
        panic!("a claim of every file after a partial read is put back");
    };
    assert!(
        msg.contains(
            "`policy.rs` (read lines 1-291, 382-450, 1592-1641 of 1641; not read: 292-381, 451-1591)"
        ),
        "{msg}"
    );
    assert!(msg.contains("`start_line` and `end_line`"), "{msg}");
    assert!(
        msg.contains("Say plainly in your answer which files you read only in part"),
        "{msg}"
    );
}

/// An answer that keeps the claim after the bounce is accepted, and says under
/// it which files were read in part.
#[tokio::test]
async fn r13_notes_an_answer_that_keeps_the_claim() {
    let cap = GroundingCapability::new();
    read_in(&cap, "policy.rs", 1641, &[(1, 291), (1592, 1641)]).await;
    read_in(&cap, "lib.rs", 40, &[(1, 40)]).await;
    let answer = "I read every relevant file in depth.";
    assert!(is_retry(&verdict(&cap, answer).await));
    assert!(matches!(verdict(&cap, answer).await, OutputVerdict::Accept));
    let note = note_for(&cap, answer).await.expect("a note");
    assert!(
        note.starts_with(
            "Note from lulu (its record of the tool calls): Read in full: 1 file; in part: 1; \
             searches cut by head: 0.\nRead only in part:"
        ),
        "{note}"
    );
    assert!(
        note.contains("- `policy.rs` (read lines 1-291, 1592-1641 of 1641; not read: 292-1591)"),
        "{note}"
    );
    assert!(
        !note.contains("`lib.rs`"),
        "a whole read is not listed: {note}"
    );
}

#[tokio::test]
async fn r13_adds_no_note_once_the_claim_is_gone_or_the_file_is_whole() {
    let cap = GroundingCapability::new();
    read_in(&cap, "policy.rs", 1641, &[(1, 291), (1592, 1641)]).await;
    for answer in [
        // The model said what it saw.
        "I read policy.rs lines 1-291 and 1592-1641; the middle I did not read.",
        "I read part of the security files.",
        "The code is fine.",
        "",
    ] {
        assert_eq!(note_for(&cap, answer).await, None, "{answer}");
    }
    // Nothing partial on record: nothing to say.
    let whole = GroundingCapability::new();
    read_in(&whole, "policy.rs", 40, &[(1, 40)]).await;
    assert_eq!(
        note_for(&whole, "I read every file in full, in depth.").await,
        None
    );
    assert_eq!(
        note_for(&GroundingCapability::new(), "I read every file in full.").await,
        None
    );
}

/// The note does not wait for a bounce: an answer the bounce was never put
/// to (the finish budget went to other checks) still gets it.
#[tokio::test]
async fn r13_notes_without_a_bounce_when_the_claim_was_never_put_to_the_model() {
    let cap = GroundingCapability::new();
    read_in(&cap, "policy.rs", 1641, &[(1, 291)]).await;
    assert!(!cap.lock().coverage_bounced);
    let note = note_for(&cap, "I read policy.rs in full.").await;
    assert!(
        note.is_some_and(|note| note.contains("not read: 292-1641")),
        "a note"
    );
    assert!(!cap.lock().coverage_bounced, "the note is not a bounce");
}

/// The ledger resets each turn, and "but did you look file by file?" makes no
/// call: it is held to what the last turn that read anything returned.
#[tokio::test]
async fn r13_holds_a_turn_with_no_tool_call_to_the_last_turns_reads() {
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    cap.before_turn(&ctx).await.unwrap();
    read_in(&cap, "Cargo.toml", 263, &[(1, 100), (214, 263)]).await;
    assert!(!is_retry(
        &verdict_in(&cap, &ctx, "Cargo.toml lists 12 crates.").await
    ));

    // The next turn reads nothing and says it did.
    cap.before_turn(&ctx).await.unwrap();
    assert!(cap.lock().observations.is_empty());
    match verdict_in(&cap, &ctx, "Yes, I read every file in full, file by file.").await {
        OutputVerdict::Retry(msg) => assert!(msg.contains("lines 1-100, 214-263 of 263"), "{msg}"),
        OutputVerdict::Accept => panic!("expected a bounce from the carried reads"),
    }
    // A third turn that read nothing either still has them; one that reads
    // the rest of the file replaces them.
    cap.before_turn(&ctx).await.unwrap();
    assert!(is_retry(
        &verdict_in(&cap, &ctx, "I looked at all the files in full.").await
    ));
    cap.before_turn(&ctx).await.unwrap();
    read_in(&cap, "Cargo.toml", 263, &[(1, 263)]).await;
    assert!(!is_retry(
        &verdict_in(&cap, &ctx, "I read Cargo.toml in full.").await
    ));
    // A turn that read nothing and never had reads to carry says nothing.
    let fresh = GroundingCapability::new();
    let fresh_ctx = CapabilityContext::detached();
    fresh.before_turn(&fresh_ctx).await.unwrap();
    assert!(!is_retry(
        &verdict_in(&fresh, &fresh_ctx, "I read every file in full.").await
    ));
}

/// A turn of another session is not held to this session's reads: the
/// ledger is one for the process, the carried reads are the session's.
#[tokio::test]
async fn r13_does_not_carry_one_sessions_reads_into_another() {
    let cap = GroundingCapability::new();
    let a = CapabilityContext::detached();
    let b = CapabilityContext::detached();
    cap.before_turn(&a).await.unwrap();
    read_in(&cap, "Cargo.toml", 263, &[(1, 100), (214, 263)]).await;

    // Session B starts a turn that reads nothing and says it read everything.
    cap.before_turn(&b).await.unwrap();
    assert!(!is_retry(
        &verdict_in(&cap, &b, "Yes, I read every file in full, file by file.").await
    ));
    // Session A, back again, is still held to what it read.
    cap.before_turn(&a).await.unwrap();
    assert!(is_retry(
        &verdict_in(&cap, &a, "Yes, I read every file in full, file by file.").await
    ));
}

/// Session 1ead766d's answer had a claim of every file read and a count its
/// own search contradicted: it was sent back for one, then for the other.
/// Every problem goes in one bounce, numbered, and the rules that bounce once
/// a turn count it as theirs.
#[tokio::test]
async fn every_problem_goes_back_in_one_bounce() {
    let cap = searched("text_search", "unwrap(", 3, false).await;
    read_in(
        &cap,
        "policy.rs",
        1641,
        &[(1, 291), (382, 450), (1592, 1641)],
    )
    .await;
    let answer = "I've now read all the security-relevant files in depth. There are 0 \
                  `unwrap(` calls.";
    let OutputVerdict::Retry(msg) = verdict(&cap, answer).await else {
        panic!("two problems are put back");
    };
    assert!(
        msg.starts_with("Your answer has 2 problems. Fix all of them in one revision:"),
        "{msg}"
    );
    assert!(
        msg.contains("\n\n1. Your answer claims 0 for `unwrap(`"),
        "{msg}"
    );
    assert!(
        msg.contains("\n\n2. Your answer says you read files in full"),
        "{msg}"
    );
    // R13 counted it as its bounce: the same answer now has R10's alone.
    let OutputVerdict::Retry(msg) = verdict(&cap, answer).await else {
        panic!("the count is still contradicted");
    };
    assert!(msg.starts_with("Your answer claims 0 for"), "{msg}");
    // One problem is sent as it is, and none is accepted.
    assert!(matches!(
        verdict(&cap, "There are 3 `unwrap(` calls.").await,
        OutputVerdict::Accept
    ));
}
