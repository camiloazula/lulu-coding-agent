//! The order of the finish rules and the words of each: an answer that breaks
//! every rule at once, and each rule's words where no other test has them.

use super::*;

/// A turn in a workspace holding one spilled output: the guard of the
/// workspace, the context of the turn, the capability, and the spill's path.
async fn turn_with_a_spill() -> (
    tempfile::TempDir,
    CapabilityContext,
    GroundingCapability,
    String,
) {
    let (dir, spill) = r11::spill_workspace(&"x".repeat(500), 100, 50);
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = Arc::from([dir.path().to_path_buf()]);
    let grounding = GroundingCapability::new();
    grounding.before_turn(&ctx).await.unwrap();
    {
        let mut ledger = grounding.lock();
        ledger.session_layout = Some(spill_layout());
        ledger.run_id = "run-r11".to_string();
    }
    (dir, ctx, grounding, spill)
}

/// Where the session of [`r11::spill_workspace`] keeps its saved outputs.
fn spill_layout() -> capabilities_core::SessionLayout {
    capabilities_core::SessionLayout::under(Path::new(".lulu/sessions"), "session-r11").unwrap()
}

/// One call of `tool` with `args` that returned `result`, in the turn of `ctx`.
async fn called(
    grounding: &GroundingCapability,
    ctx: &CapabilityContext,
    tool: &str,
    args: Value,
    result: Value,
) {
    grounding
        .after_tool(ctx, tool, &args, &mut result.to_string())
        .await;
}

/// The calls that every rule but the ones about checks and changes holds an
/// answer to: a search that found 3 `unwrap(`, a `read` of `src/views.rs`
/// that found no file, and a `read` of `policy.rs` that returned part of it.
async fn searched_missed_and_read_in_part(
    grounding: &GroundingCapability,
    ctx: &CapabilityContext,
) {
    called(
        grounding,
        ctx,
        "text_search",
        json!({"pattern": "unwrap("}),
        json!({"code": "ok", "data": {"count": 3, "truncated": false, "hits": []}}),
    )
    .await;
    called(
        grounding,
        ctx,
        "read",
        json!({"path": "src/views.rs"}),
        json!({"code": "error", "summary": "file not found", "error": "not found"}),
    )
    .await;
    called(
        grounding,
        ctx,
        "read",
        json!({"path": "policy.rs"}),
        json!({
            "code": "truncated",
            "summary": "policy.rs: 300 lines",
            "data": {"path": "policy.rs", "lines": 300, "excerpt_ranges": [[1, 100], [251, 300]]}
        }),
    )
    .await;
}

/// A bash call of `command` that exited `exit`, in the turn of `ctx`.
async fn ran_in(
    grounding: &GroundingCapability,
    ctx: &CapabilityContext,
    command: &str,
    exit: i32,
) {
    let result = json!({"code": "ok", "data": {"exit": exit, "output": "out"}});
    called(
        grounding,
        ctx,
        "bash",
        json!({ "command": command }),
        result,
    )
    .await;
}

const CUT: &str = "Your previous answer was cut off at the token limit — it is incomplete. \
                   Continue and finish it; do not claim completion until it is done.";

/// The words of each rule an answer that claims everything breaks, after
/// [`searched_missed_and_read_in_part`], from the count on.
fn claim_problems(spill: &str) -> String {
    format!(
        "Your answer claims 0 for `unwrap(`, but a search for that pattern this turn found 3 \
         hit(s). Don't report a count that contradicts your own tool result from this turn — \
         report the real count.\n\n\
         4. Your answer names `{spill}`, a saved output you did not read: only its start and \
         end were shown to you. `read` the part you need and check it before you finish.\n\n\
         5. `src/views.rs` was not found, and you have not looked at `src`. `read` it, or say \
         in your answer that `src/views.rs` is not there."
    )
}

/// An answer that breaks every rule: a cut one goes back alone, and any other
/// has every problem in one bounce, in the order the rules run: the tool that
/// did not run, the failed check, the count, the spill, the missing file, the
/// partial read, the citation.
#[tokio::test]
async fn every_problem_goes_back_in_the_order_the_rules_run() {
    let (_dir, ctx, grounding, spill) = turn_with_a_spill().await;
    ran_in(&grounding, &ctx, "cargo test", 1).await;
    ran_in(&grounding, &ctx, "cargo test", 127).await;
    searched_missed_and_read_in_part(&grounding, &ctx).await;
    let answer = format!(
        "All tests pass. There are 0 `unwrap(` calls. The log is in {spill}. I read policy.rs \
         in full. The pool is sized in `pool.rs:12`."
    );
    let mut cut = ctx.clone();
    cut.run.stop_reason = Some(StopReason::MaxTokens);
    match grounding.before_finish(&cut, &answer).await {
        OutputVerdict::Retry(text) => assert_eq!(text, CUT),
        OutputVerdict::Accept => panic!("a cut answer goes back"),
    }
    let OutputVerdict::Retry(text) = grounding.before_finish(&ctx, &answer).await else {
        panic!("every rule is broken");
    };
    let expected = format!(
        "Your answer has 7 problems. Fix all of them in one revision:\n\n\
         1. `cargo test` did not run (exit 127: the command was not found or could not start), \
         so it checked nothing. Run a check that exists and say what the result was, or say in \
         your answer that you did not verify it.\n\n\
         2. You said it works, but `cargo test` failed with exit 1 and no check of its kind has \
         passed since. Fix the code, run it again and say what the result was. Do not change \
         the test to make it pass.\n\nDiagnostic:\nout\n\n\
         3. {}\n\n\
         6. {}\n\n\
         7. {}",
        claim_problems(&spill),
        partial_read_problem(),
        citation_problem(),
    );
    assert_eq!(text, expected);
}

/// A turn that did work with no `bash` call and wrote nothing, and claims a
/// change: the fabricated change goes first, before the rules about claims.
#[tokio::test]
async fn a_fabricated_change_goes_back_before_the_rules_about_claims() {
    let (_dir, ctx, grounding, spill) = turn_with_a_spill().await;
    searched_missed_and_read_in_part(&grounding, &ctx).await;
    let answer = format!(
        "I modified lib.rs to fix the bug. There are 0 `unwrap(` calls. The log is in {spill}. I read \
         policy.rs in full. The pool is sized in `pool.rs:12`."
    );
    let OutputVerdict::Retry(text) = grounding.before_finish(&ctx, &answer).await else {
        panic!("every rule is broken");
    };
    let claims = claim_problems(&spill)
        .replace("\n\n4. ", "\n\n3. ")
        .replace("\n\n5. ", "\n\n4. ");
    let expected = format!(
        "Your answer has 6 problems. Fix all of them in one revision:\n\n\
         1. You described making a code change, but no `write` or `edit` succeeded this turn. \
         Either apply the change with the edit/write tool now, or correct your answer to say \
         it has not been made yet.\n\n\
         2. {claims}\n\n\
         5. {}\n\n\
         6. {}",
        partial_read_problem(),
        citation_problem(),
    );
    assert_eq!(text, expected);
}

/// What the partial read of `policy.rs` sends back.
fn partial_read_problem() -> &'static str {
    "Your answer says you read files in full, but the reads on record show only part of a \
     file: `policy.rs` (read lines 1-100, 251-300 of 300; not read: 101-250). Read those lines \
     with `read` (`start_line` and `end_line`), or say plainly in your answer which files you \
     read only in part."
}

/// What the citation of `pool.rs:12` sends back.
fn citation_problem() -> &'static str {
    "These citations point at lines the tools did not show you this session, or at no file:\n\
     - `pool.rs:12` (the answer): no file `pool.rs` is in the workspace.\n\
     Cite only lines you were shown: read them with `read` and cite what you read, or drop the \
     line numbers. In a file you wrote, fix it with `edit`."
}

/// The words of a count the searches do not back: a number a whole search
/// contradicts, one under a capped search's floor, and a zero from output
/// that `| head` cut.
#[tokio::test]
async fn the_words_of_a_count_the_searches_do_not_back() {
    let grounding = searched("text_search", "unwrap(", 3, false).await;
    match verdict(&grounding, "There are 12 `unwrap(` calls.").await {
        OutputVerdict::Retry(text) => assert_eq!(
            text,
            "Your answer claims 12 for `unwrap(`, but a search for that pattern this turn found \
             3 hit(s). Don't report a count that contradicts your own tool result from this \
             turn — report the real count."
        ),
        OutputVerdict::Accept => panic!("the search found 3"),
    }
    let grounding = searched("text_search", "unwrap(", 3, true).await;
    match verdict(&grounding, "There are 2 `unwrap(` calls.").await {
        OutputVerdict::Retry(text) => assert!(
            text.starts_with(
                "Your answer claims 2 for `unwrap(`, but a search for that pattern this turn \
                 found at least 3 hit(s)."
            ),
            "{text}"
        ),
        OutputVerdict::Accept => panic!("the search found at least 3"),
    }
    let grounding = GroundingCapability::new();
    let lines = "src/a.rs:1:// TODO a\nsrc/a.rs:2:// TODO b\nsrc/a.rs:3:// TODO c";
    printed(
        &grounding,
        "grep -rn 'todo\\|fixme' src | head -3",
        lines,
        false,
    )
    .await;
    match verdict(&grounding, "There are zero fixme comments.").await {
        OutputVerdict::Retry(text) => assert_eq!(
            text,
            "Your answer claims zero/none for `fixme`, but the command that searched for it \
             this turn printed only part of its matches (`| head`, or a cut output), so what it \
             shows says nothing of the rest. Search again without the cut, or say the result \
             was only the first matches."
        ),
        OutputVerdict::Accept => panic!("a zero from a cut output"),
    }
}

/// The words of a quote from the part of a saved output the model was not
/// shown.
#[tokio::test]
async fn the_words_of_a_quote_from_an_unseen_part_of_a_spill() {
    let secret = "MIDDLE_ONLY_marker_line_the_model_never_saw_0123456789";
    let content = format!("{}\n{}\n{}", "h".repeat(100), secret, "t".repeat(50));
    let (dir, _spill) = r11::spill_workspace(&content, 100, 50);
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = Arc::from([dir.path().to_path_buf()]);
    let grounding = GroundingCapability::new();
    grounding.before_turn(&ctx).await.unwrap();
    {
        let mut ledger = grounding.lock();
        ledger.session_layout = Some(spill_layout());
        ledger.run_id = "run-r11".to_string();
    }
    let answer = format!("The output includes `{secret}` so we are fine.");
    match grounding.before_finish(&ctx, &answer).await {
        OutputVerdict::Retry(text) => assert_eq!(
            text,
            format!(
                "Your answer quotes `{secret}`, which is in a part of \
                 `.lulu/sessions/session-r11/tool-cache/call-r11.txt` (line 2) that you were not \
                 shown. `read` that file around line 2 and correct the quote, or take it out."
            )
        ),
        OutputVerdict::Accept => panic!("a quote from the unseen middle"),
    }
}

/// The words of a missing file: one outside the workspace, and one the answer
/// describes as there.
#[tokio::test]
async fn the_words_of_a_file_that_was_not_there() {
    let (_dir, ctx, grounding, _spill) = turn_with_a_spill().await;
    let missed = json!({"code": "error", "summary": "file not found", "error": "not found"});
    called(
        &grounding,
        &ctx,
        "read",
        json!({"path": "/elsewhere/views.rs"}),
        missed,
    )
    .await;
    match grounding.before_finish(&ctx, "It renders the pages.").await {
        OutputVerdict::Retry(text) => assert_eq!(
            text,
            "`/elsewhere/views.rs` was not found. Say in your answer that `/elsewhere/views.rs` \
             is not there; do not describe it."
        ),
        OutputVerdict::Accept => panic!("a miss nothing looked into"),
    }
    match grounding
        .before_finish(&ctx, "/elsewhere/views.rs defines the pages.")
        .await
    {
        OutputVerdict::Retry(text) => assert_eq!(
            text,
            "Your answer describes `/elsewhere/views.rs`, but your `read` of it found no file. \
             Say that it is not there, or `read` the file that is."
        ),
        OutputVerdict::Accept => panic!("an answer that describes the missing file"),
    }
}
