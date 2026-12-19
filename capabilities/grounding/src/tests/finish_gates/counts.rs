//! Counts claimed against what a search found, and an answer cut short.

use super::*;

#[tokio::test]
async fn before_finish_bounces_search_contradicted_zero_claim() {
    let capability = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    let mut result =
        r#"{"code":"ok","data":{"count":344,"hits":[],"files_scanned":10}}"#.to_string();
    capability
        .after_tool(
            &ctx,
            "text_search",
            &json!({"pattern": "unwrap("}),
            &mut result,
        )
        .await;
    match capability
        .before_finish(&ctx, "I found 0 unwrap() calls in the codebase.")
        .await
    {
        OutputVerdict::Retry(message) => assert!(message.contains("344")),
        OutputVerdict::Accept => panic!("expected retry on contradicted zero claim"),
    }
}

#[tokio::test]
async fn before_finish_accepts_a_true_zero_search_result() {
    let capability = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    // the search genuinely found nothing — reporting 0 is correct, not a
    // contradiction, so the contradicted-count rule must not fire.
    let mut result = r#"{"code":"ok","data":{"count":0,"hits":[],"files_scanned":10}}"#.to_string();
    capability
        .after_tool(
            &ctx,
            "text_search",
            &json!({"pattern": "dbg!("}),
            &mut result,
        )
        .await;
    assert!(matches!(
        capability
            .before_finish(&ctx, "0 dbg!() calls found.")
            .await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn before_finish_accepts_an_unrelated_zero_claim_in_a_different_sentence() {
    let capability = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    let mut result = r#"{"code":"ok","data":{"count":5,"hits":[],"files_scanned":3}}"#.to_string();
    capability
        .after_tool(
            &ctx,
            "text_search",
            &json!({"pattern": "unwrap("}),
            &mut result,
        )
        .await;
    // the zero-claim is about a DIFFERENT pattern in a separate sentence, so
    // it must not be blamed on unwrap('s nonzero hits.
    assert!(matches!(
        capability
            .before_finish(
                &ctx,
                "Found 5 unwrap() calls. Separately, 0 SQL injection issues were found."
            )
            .await,
        OutputVerdict::Accept
    ));
}

/// A count of things named like the pattern of a `text_search` is no claim
/// about its hits; a count of its matches is.
#[tokio::test]
async fn before_finish_does_not_hold_a_count_of_things_to_a_search_for_their_word() {
    let capability = searched("text_search", "plugins", 11, false).await;
    assert!(!is_retry(
        &verdict(&capability, "There are 5 plugins installed.").await
    ));
    assert!(is_retry(
        &verdict(&capability, "I found 5 matches for plugins.").await
    ));
}

/// A count of results, instances or times of a plain word is a count of what
/// the search found, whatever the pattern.
#[tokio::test]
async fn before_finish_bounces_a_wrong_count_said_in_results_instances_or_times() {
    for answer in [
        "The search returned 12 results for needle.",
        "There are 12 instances of needle.",
        "Needle is used 12 times.",
    ] {
        let capability = searched("text_search", "needle", 3, false).await;
        assert!(is_retry(&verdict(&capability, answer).await), "{answer}");
    }
}

#[tokio::test]
async fn before_finish_bounces_a_fabricated_nonzero_count() {
    let capability = searched("text_search", "needle", 3, false).await;
    let ctx = CapabilityContext::detached();
    match capability
        .before_finish(&ctx, "I found 12 matches of `needle` in the workspace.")
        .await
    {
        OutputVerdict::Retry(message) => {
            assert!(message.contains("12"), "{message}");
            assert!(message.contains("found 3 hit(s)"), "{message}");
            assert!(
                message.contains("a `text_search` for it found 3 hit(s)"),
                "{message}"
            );
        }
        OutputVerdict::Accept => panic!("expected retry on a fabricated count"),
    }
}

#[tokio::test]
async fn before_finish_accepts_the_real_nonzero_count() {
    let capability = searched("text_search", "needle", 3, false).await;
    let ctx = CapabilityContext::detached();
    for answer in [
        "`needle` appears 3 times.",
        "There are 3 matches for needle, on line 12 and line 40.",
        "The first 2 hits for needle are in src/lib.rs; 3 needle occurrences in all.",
    ] {
        assert!(
            matches!(
                capability.before_finish(&ctx, answer).await,
                OutputVerdict::Accept
            ),
            "{answer}"
        );
    }
}

#[tokio::test]
async fn before_finish_takes_a_capped_count_as_a_floor() {
    // The search stopped at its limit of 200: the total is at least 200, so
    // a larger claim may be true, and a smaller one cannot be.
    let capability = searched("text_search", "unwrap(", 200, true).await;
    let ctx = CapabilityContext::detached();
    assert!(matches!(
        capability
            .before_finish(&ctx, "There are 344 unwrap( calls.")
            .await,
        OutputVerdict::Accept
    ));
    assert!(matches!(
        capability
            .before_finish(&ctx, "There are 150 unwrap( calls.")
            .await,
        OutputVerdict::Retry(_)
    ));
}

/// A count problem goes back once a turn: a model that stands by a count it
/// counted another way is not sent back for it again, and another wrong count
/// is a new problem.
#[tokio::test]
async fn before_finish_sends_a_contradicted_count_back_once() {
    let capability = searched("text_search", "needle", 3, false).await;
    let answer = "I found 12 matches of `needle` in the workspace.";
    assert!(is_retry(&verdict(&capability, answer).await));
    assert!(!is_retry(&verdict(&capability, answer).await));
    assert!(is_retry(
        &verdict(
            &capability,
            "I found 9 matches of `needle` in the workspace."
        )
        .await
    ));
}

/// `ast_search` counts are checked like `text_search` ones: a complete
/// structural search that found 3 contradicts a claim of 12.
#[tokio::test]
async fn before_finish_bounces_an_inflated_ast_search_count() {
    let capability = searched("ast_search", "fn $NAME() {}", 3, false).await;
    let ctx = CapabilityContext::detached();
    match capability
        .before_finish(
            &ctx,
            "There are 12 matches of `fn $NAME() {}` in the crate.",
        )
        .await
    {
        OutputVerdict::Retry(message) => {
            assert!(message.contains("12"), "{message}");
            assert!(message.contains("found 3 hit(s)"), "{message}");
        }
        OutputVerdict::Accept => panic!("expected retry on an inflated ast_search count"),
    }
}

/// An `ast_search` that stopped at its limit gives a floor, not a total, so a
/// larger claim may be true.
#[tokio::test]
async fn before_finish_takes_a_capped_ast_search_count_as_a_floor() {
    let capability = searched("ast_search", "fn $NAME() {}", 50, true).await;
    let ctx = CapabilityContext::detached();
    assert!(matches!(
        capability
            .before_finish(
                &ctx,
                "There are 120 matches of `fn $NAME() {}` in the crate."
            )
            .await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn before_finish_does_not_read_ten_as_zero() {
    let capability = searched("text_search", "unwrap(", 10, false).await;
    let ctx = CapabilityContext::detached();
    assert!(matches!(
        capability
            .before_finish(&ctx, "Found 10 unwrap( calls in the crate.")
            .await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn before_finish_refuses_truncated_answer() {
    let capability = GroundingCapability::new();
    let mut ctx = CapabilityContext::detached();
    ctx.run.stop_reason = Some(StopReason::MaxTokens);
    assert!(matches!(
        capability.before_finish(&ctx, "Here is the answer.").await,
        OutputVerdict::Retry(_)
    ));
}
