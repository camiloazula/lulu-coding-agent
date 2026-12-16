//! The turn's ledger: fabricated changes, unverified success, what counts as a run, shell views.

use super::*;

#[tokio::test]
async fn before_turn_resets_ledger() {
    let capability = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    let mut result = r#"{"code":"ok"}"#.to_string();
    capability
        .after_tool(&ctx, "read", &json!({"path": "x.rs"}), &mut result)
        .await;
    assert_eq!(capability.lock().reads.unchanged_reads(), vec!["x.rs"]);
    capability.before_turn(&ctx).await.unwrap();
    assert!(capability.lock().reads.unchanged_reads().is_empty());
}

#[tokio::test]
async fn before_finish_bounces_fabricated_change() {
    let capability = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    // did tool work this turn (a read) but claims a change with no write
    let mut rd = r#"{"code":"ok"}"#.to_string();
    capability
        .after_tool(&ctx, "read", &json!({"path": "x.rs"}), &mut rd)
        .await;
    assert!(matches!(
        capability
            .before_finish(&ctx, "I edited the file to fix the bug.")
            .await,
        OutputVerdict::Retry(_)
    ));
    // once a write is recorded, the same claim is accepted
    let mut result = r#"{"code":"ok"}"#.to_string();
    capability
        .after_tool(&ctx, "write", &json!({"path": "x.rs"}), &mut result)
        .await;
    assert!(matches!(
        capability
            .before_finish(&ctx, "I edited the file to fix the bug.")
            .await,
        OutputVerdict::Accept
    ));
}

/// A `write` of what the file already held is no change: the claim "I edited
/// the file" after it is as fabricated as after a read.
#[tokio::test]
async fn before_finish_bounces_a_change_claimed_after_an_unchanged_write() {
    let capability = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    let mut unchanged = json!({
        "code": "ok",
        "summary": "UNCHANGED x.rs: it already has exactly this content",
        "data": {"path": "x.rs", "unchanged": true}
    })
    .to_string();
    capability
        .after_tool(&ctx, "write", &json!({"path": "x.rs"}), &mut unchanged)
        .await;
    assert!(matches!(
        capability
            .before_finish(&ctx, "I edited the file to fix the bug.")
            .await,
        OutputVerdict::Retry(_)
    ));
}

#[tokio::test]
async fn before_finish_skips_pure_recall_turn() {
    // No tool work this turn (e.g. a "what did you change?" follow-up that
    // truthfully describes a prior turn's edit) must NOT be bounced.
    let capability = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    assert!(matches!(
        capability
            .before_finish(&ctx, "Earlier I edited the file; all tests pass.")
            .await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn before_finish_bounces_unverified_success() {
    let capability = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    // changed code this turn (a write) and claims success, but nothing ran
    let mut wr = r#"{"code":"ok"}"#.to_string();
    capability
        .after_tool(&ctx, "write", &json!({"path": "x.rs"}), &mut wr)
        .await;
    assert!(matches!(
        capability.before_finish(&ctx, "All tests pass now.").await,
        OutputVerdict::Retry(_)
    ));
    // a failing test recorded → re-injects the diagnostic
    let mut result = r#"{"code":"ok","data":{"exit":1,"output":"FAILED: 1 test"}}"#.to_string();
    capability
        .after_tool(&ctx, "bash", &json!({"command": "cargo test"}), &mut result)
        .await;
    match capability.before_finish(&ctx, "All tests pass now.").await {
        OutputVerdict::Retry(message) => assert!(message.contains("FAILED: 1 test")),
        OutputVerdict::Accept => panic!("expected retry on failing test"),
    }
}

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
        let capability = GroundingCapability::new();
        heard(&capability, "edit", json!({"path": "check.py"}), OK).await;
        ran(&capability, command, 0).await;
        assert!(
            matches!(
                verdict(&capability, "It works now.").await,
                OutputVerdict::Accept
            ),
            "{command}"
        );
    }
    // Whatever the exit code: the model saw the result, and the
    // outstanding-failure check is about the known runners.
    let capability = GroundingCapability::new();
    heard(&capability, "write", json!({"path": "check.py"}), OK).await;
    ran(&capability, "python3 check.py", 1).await;
    assert!(matches!(
        verdict(&capability, "It works now.").await,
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
        let capability = GroundingCapability::new();
        heard(&capability, "write", json!({"path": "check.py"}), OK).await;
        match verdict(&capability, answer).await {
            OutputVerdict::Retry(text) => assert_eq!(text, UNVERIFIED_CHANGE, "{answer}"),
            OutputVerdict::Accept => panic!("accepted: {answer}"),
        }
    }
    // A run, then another change: the run checked the code as it was.
    let capability = GroundingCapability::new();
    heard(&capability, "write", json!({"path": "check.py"}), OK).await;
    ran(&capability, "python3 check.py", 0).await;
    heard(&capability, "edit", json!({"path": "check.py"}), OK).await;
    match verdict(&capability, "It works now.").await {
        OutputVerdict::Retry(text) => assert_eq!(text, UNVERIFIED_CHANGE),
        OutputVerdict::Accept => panic!("a change after the run is unchecked"),
    }
    // Run again: accepted.
    ran(&capability, "python3 check.py", 0).await;
    assert!(matches!(
        verdict(&capability, "It works now.").await,
        OutputVerdict::Accept
    ));
}

/// What does not count as a run: a call that gathered, one that never
/// completed, one that never started, a change that landed on nothing.
#[tokio::test]
async fn gathering_and_failed_dispatches_are_no_run() {
    let capability = GroundingCapability::new();
    heard(&capability, "write", json!({"path": "check.py"}), OK).await;
    // Gathering through the shell, and through the tools.
    for command in [
        "cat check.py",
        "ls -la",
        "grep -n main check.py | head",
        "cd app && cat check.py | head",
    ] {
        ran(&capability, command, 0).await;
    }
    heard(&capability, "read", json!({"path": "check.py"}), OK).await;
    heard(&capability, "text_search", json!({"pattern": "main"}), OK).await;
    // A denied call has no exit code; 126 and 127 never started the command.
    heard(
        &capability,
        "bash",
        json!({"command": "python3 check.py"}),
        r#"{"code":"error","error":"denied: not allowed"}"#,
    )
    .await;
    ran(&capability, "python3 check.py", 127).await;
    ran(&capability, "./check.sh", 126).await;
    assert!(matches!(
        verdict(&capability, "It works now.").await,
        OutputVerdict::Retry(_)
    ));
    // A `write` of what the file already held changed nothing: the run before
    // it still checks the file.
    let capability = GroundingCapability::new();
    heard(&capability, "write", json!({"path": "check.py"}), OK).await;
    ran(&capability, "python3 check.py", 0).await;
    let unchanged = json!({
        "code": "ok",
        "summary": "UNCHANGED check.py: it already has exactly this content",
        "data": {"path": "check.py", "unchanged": true}
    })
    .to_string();
    heard(
        &capability,
        "write",
        json!({"path": "check.py"}),
        &unchanged,
    )
    .await;
    assert!(matches!(
        verdict(&capability, "It works now.").await,
        OutputVerdict::Accept
    ));
    // A failed edit changed nothing either.
    heard(
        &capability,
        "edit",
        json!({"path": "check.py"}),
        r#"{"code":"error"}"#,
    )
    .await;
    assert!(matches!(
        verdict(&capability, "It works now.").await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn after_tool_records_shell_views_the_model_saw_whole() {
    let capability = GroundingCapability::new();
    let mut ctx = CapabilityContext::detached();
    // A tiny window: the offload budget clamps to its 1000-char floor.
    ctx.model.limits = model::ModelLimits::with_window(1, model::LimitSource::Engine);
    // A command longer than the ledger's 200-char target cap: the view keeps
    // it whole, so a spill path at its end still matches.
    let command = format!("cd {} && head -5 call-r11.txt", "d/".repeat(120));
    let small = json!({"code": "ok", "data": {"exit": 0, "output": "seen line"}}).to_string();
    capability
        .after_tool(
            &ctx,
            "bash",
            &json!({"command": command}),
            &mut small.clone(),
        )
        .await;
    let big = json!({"code": "ok", "data": {"exit": 0, "output": "x".repeat(2000)}}).to_string();
    capability
        .after_tool(
            &ctx,
            "bash",
            &json!({"command": "cat big.txt"}),
            &mut big.clone(),
        )
        .await;

    let views = capability.lock().reads.shell_views.clone();
    assert_eq!(views.len(), 1, "an offloaded result is not credited");
    assert_eq!(views[0].command, command);
    assert_eq!(views[0].evidence, vec!["seen line".to_string()]);
}
