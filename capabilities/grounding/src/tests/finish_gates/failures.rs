//! Failures that are no longer told, and verify commands that did not run.

use super::*;

/// The outstanding-failure check is about the code the check ran on: a failure
/// of code that was changed since says nothing about it now, and the
/// changed-after-failure check asks for that check to run again.
#[tokio::test]
async fn a_failure_of_code_that_has_since_changed_is_not_told() {
    // fails, edit, another command that works: no other command passes a failed
    // check, so the changed-after-failure check bounces it, though the
    // unrun-change check would see a run.
    for command in ["echo ok", "python3 main.py"] {
        let cap = GroundingCapability::new();
        ran(&cap, "pytest", 1).await;
        heard(&cap, "edit", json!({"path": "main.py"}), OK).await;
        ran(&cap, command, 0).await;
        match verdict(&cap, "All tests pass.").await {
            OutputVerdict::Retry(text) => {
                assert_eq!(text, failed_check_changed_since("pytest"), "{command}");
            }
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
    // fails, no change: the outstanding-failure check.
    let cap = GroundingCapability::new();
    ran(&cap, "pytest", 1).await;
    match verdict(&cap, "The tests pass.").await {
        OutputVerdict::Retry(text) => assert!(text.contains("failed with exit 1"), "{text}"),
        OutputVerdict::Accept => panic!("the failure stands"),
    }
    // fails, edit, fails again: the outstanding-failure check, the last check
    // is the failure.
    let cap = GroundingCapability::new();
    ran(&cap, "pytest", 1).await;
    heard(&cap, "edit", json!({"path": "main.py"}), OK).await;
    ran(&cap, "pytest", 1).await;
    match verdict(&cap, "The tests pass.").await {
        OutputVerdict::Retry(text) => assert!(text.contains("failed with exit 1"), "{text}"),
        OutputVerdict::Accept => panic!("the failure stands"),
    }
    // A change through the shell is a change too: the changed-after-failure
    // check, until the check passes.
    let cap = GroundingCapability::new();
    ran(&cap, "pytest", 1).await;
    ran(&cap, "sed -i 's/a/b/' main.py", 0).await;
    ran(&cap, "python3 main.py", 0).await;
    match verdict(&cap, "It works now.").await {
        OutputVerdict::Retry(text) => assert_eq!(text, failed_check_changed_since("pytest")),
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
    // bounces even though the answer makes NO success claim at all — that's the
    // exact bug this rule fixes (the unverified-change rule alone would not
    // catch it).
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
    // The undisclosed-tool-failure rule must never fire when no verify-like
    // command ran this turn at all.
    assert!(matches!(
        cap.before_finish(&ctx, "Here is my report.").await,
        OutputVerdict::Accept
    ));
}
