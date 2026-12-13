//! Counts claimed against what a search found, a cut answer, and the edit gates.

use super::*;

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
