use super::*;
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
    ctx.stop_reason = Some(StopReason::MaxTokens);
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
        ToolGate::Deny(_)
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
    ctx.limits = model::ModelLimits::with_window(1, model::LimitSource::Engine);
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
