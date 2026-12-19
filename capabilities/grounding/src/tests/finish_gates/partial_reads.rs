//! A whole read claimed after a partial one, the note that names the lines, one bounce.

use super::*;

/// [`verdict`] in the session of `ctx`.
async fn verdict_in(
    capability: &GroundingCapability,
    ctx: &CapabilityContext,
    answer: &str,
) -> OutputVerdict {
    capability.before_finish(ctx, answer).await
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

async fn read_in(
    capability: &GroundingCapability,
    path: &str,
    total: usize,
    ranges: &[(usize, usize)],
) {
    heard(
        capability,
        "read",
        json!({ "path": path }),
        &read_of(path, total, ranges),
    )
    .await;
}

/// The answer of the audited session: "in full" after head-and-tail reads.
#[tokio::test]
async fn partial_read_bounces_a_whole_read_claimed_after_a_partial_one() {
    let capability = GroundingCapability::new();
    read_in(&capability, "AGENTS.md", 40, &[(1, 40)]).await;
    read_in(&capability, "Cargo.toml", 263, &[(1, 100), (214, 263)]).await;
    for answer in [
        "I read Cargo.toml in full: it lists the workspace members.",
        "Yes, I looked at every file, file by file.",
        "I went through all the files line by line.",
    ] {
        capability.lock().claims.coverage_bounced = false;
        match verdict(&capability, answer).await {
            OutputVerdict::Retry(message) => {
                assert!(
                    message.contains(
                        "`Cargo.toml` (read lines 1-100, 214-263 of 263; not read: 101-213)"
                    ),
                    "{answer}: {message}"
                );
                assert!(!message.contains("AGENTS.md"), "{answer}: {message}");
            }
            OutputVerdict::Accept => panic!("expected a bounce: {answer}"),
        }
    }
    // Once a turn: the answer that still says it is let through.
    capability.lock().claims.coverage_bounced = false;
    assert!(matches!(
        verdict(&capability, "I read Cargo.toml in full.").await,
        OutputVerdict::Retry(_)
    ));
    assert!(matches!(
        verdict(&capability, "I read Cargo.toml in full.").await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn partial_read_accepts_a_whole_read_a_disclosure_and_a_denial() {
    let capability = GroundingCapability::new();
    read_in(&capability, "AGENTS.md", 40, &[(1, 40)]).await;
    read_in(&capability, "Cargo.toml", 263, &[(1, 100), (214, 263)]).await;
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
            !is_retry(&verdict(&capability, answer).await),
            "no bounce expected: {answer}"
        );
    }
    // Two ranged reads that add up to the whole file are a whole read.
    let capability = GroundingCapability::new();
    read_in(&capability, "lib.rs", 90, &[(1, 50)]).await;
    read_in(&capability, "lib.rs", 90, &[(51, 90)]).await;
    assert!(!is_retry(
        &verdict(&capability, "I read lib.rs in full.").await
    ));
}

/// The note `finish_note` adds under `answer`.
async fn note_for(capability: &GroundingCapability, answer: &str) -> Option<String> {
    capability
        .finish_note(&CapabilityContext::detached(), answer)
        .await
}

/// The bounce names the lines of each file that were not read, and what to do.
#[tokio::test]
async fn partial_read_names_the_lines_that_were_not_read() {
    let capability = GroundingCapability::new();
    read_in(
        &capability,
        "policy.rs",
        1641,
        &[(1, 291), (382, 450), (1592, 1641)],
    )
    .await;
    let OutputVerdict::Retry(message) = verdict(
        &capability,
        "I've now read all the security-relevant files in depth.",
    )
    .await
    else {
        panic!("a claim of every file after a partial read is put back");
    };
    assert!(
        message.contains(
            "`policy.rs` (read lines 1-291, 382-450, 1592-1641 of 1641; not read: 292-381, 451-1591)"
        ),
        "{message}"
    );
    assert!(message.contains("`start_line` and `end_line`"), "{message}");
    assert!(
        message.contains("Say plainly in your answer which files you read only in part"),
        "{message}"
    );
}

/// An answer that keeps the claim after the bounce is accepted, and says under
/// it which files were read in part.
#[tokio::test]
async fn partial_read_notes_an_answer_that_keeps_the_claim() {
    let capability = GroundingCapability::new();
    read_in(&capability, "policy.rs", 1641, &[(1, 291), (1592, 1641)]).await;
    read_in(&capability, "lib.rs", 40, &[(1, 40)]).await;
    let answer = "I read every relevant file in depth.";
    assert!(is_retry(&verdict(&capability, answer).await));
    assert!(matches!(
        verdict(&capability, answer).await,
        OutputVerdict::Accept
    ));
    let note = note_for(&capability, answer).await.expect("a note");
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
async fn partial_read_adds_no_note_once_the_claim_is_gone_or_the_file_is_whole() {
    let capability = GroundingCapability::new();
    read_in(&capability, "policy.rs", 1641, &[(1, 291), (1592, 1641)]).await;
    for answer in [
        // The model said what it saw.
        "I read policy.rs lines 1-291 and 1592-1641; the middle I did not read.",
        "I read part of the security files.",
        "The code is fine.",
        "",
    ] {
        assert_eq!(note_for(&capability, answer).await, None, "{answer}");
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
async fn partial_read_notes_without_a_bounce_when_the_claim_was_never_put_to_the_model() {
    let capability = GroundingCapability::new();
    read_in(&capability, "policy.rs", 1641, &[(1, 291)]).await;
    assert!(!capability.lock().claims.coverage_bounced);
    let note = note_for(&capability, "I read policy.rs in full.").await;
    assert!(
        note.is_some_and(|note| note.contains("not read: 292-1641")),
        "a note"
    );
    assert!(
        !capability.lock().claims.coverage_bounced,
        "the note is not a bounce"
    );
}

/// The ledger resets each turn, and "but did you look file by file?" makes no
/// call: it is held to what the last turn that read anything returned.
#[tokio::test]
async fn partial_read_holds_a_turn_with_no_tool_call_to_the_last_turns_reads() {
    let capability = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    capability.before_turn(&ctx).await.unwrap();
    read_in(&capability, "Cargo.toml", 263, &[(1, 100), (214, 263)]).await;
    assert!(!is_retry(
        &verdict_in(&capability, &ctx, "Cargo.toml lists 12 crates.").await
    ));

    // The next turn reads nothing and says it did.
    capability.before_turn(&ctx).await.unwrap();
    assert!(capability.lock().observations.is_empty());
    match verdict_in(
        &capability,
        &ctx,
        "Yes, I read every file in full, file by file.",
    )
    .await
    {
        OutputVerdict::Retry(message) => {
            assert!(message.contains("lines 1-100, 214-263 of 263"), "{message}");
        }
        OutputVerdict::Accept => panic!("expected a bounce from the carried reads"),
    }
    // A third turn that read nothing either still has them; one that reads
    // the rest of the file replaces them.
    capability.before_turn(&ctx).await.unwrap();
    assert!(is_retry(
        &verdict_in(&capability, &ctx, "I looked at all the files in full.").await
    ));
    capability.before_turn(&ctx).await.unwrap();
    read_in(&capability, "Cargo.toml", 263, &[(1, 263)]).await;
    assert!(!is_retry(
        &verdict_in(&capability, &ctx, "I read Cargo.toml in full.").await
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
async fn partial_read_does_not_carry_one_sessions_reads_into_another() {
    let capability = GroundingCapability::new();
    let session_a = CapabilityContext::detached();
    let session_b = CapabilityContext::detached();
    capability.before_turn(&session_a).await.unwrap();
    read_in(&capability, "Cargo.toml", 263, &[(1, 100), (214, 263)]).await;

    // Session B starts a turn that reads nothing and says it read everything.
    capability.before_turn(&session_b).await.unwrap();
    assert!(!is_retry(
        &verdict_in(
            &capability,
            &session_b,
            "Yes, I read every file in full, file by file."
        )
        .await
    ));
    // Session A, back again, is still held to what it read.
    capability.before_turn(&session_a).await.unwrap();
    assert!(is_retry(
        &verdict_in(
            &capability,
            &session_a,
            "Yes, I read every file in full, file by file."
        )
        .await
    ));
}

/// Session 1ead766d's answer had a claim of every file read and a count its
/// own search contradicted: it was sent back for one, then for the other.
/// Every problem goes in one bounce, numbered, and the rules that bounce once
/// a turn count it as theirs.
#[tokio::test]
async fn every_problem_goes_back_in_one_bounce() {
    let capability = searched("text_search", "unwrap(", 3, false).await;
    read_in(
        &capability,
        "policy.rs",
        1641,
        &[(1, 291), (382, 450), (1592, 1641)],
    )
    .await;
    let answer = "I've now read all the security-relevant files in depth. There are 0 \
                  `unwrap(` calls.";
    let OutputVerdict::Retry(message) = verdict(&capability, answer).await else {
        panic!("two problems are put back");
    };
    assert!(
        message.starts_with("Your answer has 2 problems. Fix all of them in one revision:"),
        "{message}"
    );
    assert!(
        message.contains("\n\n1. Your answer claims 0 for `unwrap(`"),
        "{message}"
    );
    assert!(
        message.contains("\n\n2. Your answer says you read files in full"),
        "{message}"
    );
    // The partial-read rule counted it as its bounce, and the count went back
    // with it: the same answer is accepted. Another wrong count is a new
    // problem and goes back.
    assert!(matches!(
        verdict(&capability, answer).await,
        OutputVerdict::Accept
    ));
    let OutputVerdict::Retry(message) = verdict(&capability, "There are 7 `unwrap(` calls.").await
    else {
        panic!("another wrong count is a new problem");
    };
    assert!(message.starts_with("Your answer claims 7 for"), "{message}");
    // One problem is sent as it is, and none is accepted.
    assert!(matches!(
        verdict(&capability, "There are 3 `unwrap(` calls.").await,
        OutputVerdict::Accept
    ));
}
