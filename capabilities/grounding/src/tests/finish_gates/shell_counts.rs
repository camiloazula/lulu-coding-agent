//! A count held to what a shell search printed, its pipe and its cut.

use super::*;

/// A count claimed from a `grep -c` or a `grep -rn | wc -l` is held to what
/// that line printed, as a claim from a `text_search` is.
#[tokio::test]
async fn contradicted_count_holds_a_count_to_what_a_shell_search_printed() {
    let capability = GroundingCapability::new();
    printed(&capability, "grep -c TODO src/a.rs", "3", false).await;
    match verdict(&capability, "There are 12 todo matches in `src/a.rs`.").await {
        OutputVerdict::Retry(message) => {
            assert!(message.contains("found 3 hit(s)"), "{message}");
            assert!(
                message.contains("`grep -c TODO src/a.rs` found 3 hit(s)"),
                "{message}"
            );
        }
        OutputVerdict::Accept => panic!("expected a bounce on a count the grep contradicts"),
    }
    assert!(!is_retry(
        &verdict(&capability, "There are 3 todo matches in `src/a.rs`.").await
    ));

    // Listed matches, behind a `cd` and a banner, and counted by `wc -l`.
    let capability = GroundingCapability::new();
    printed(
        &capability,
        "cd /ws && echo \"=== todo ===\" && grep -rn TODO src",
        "=== todo ===\nsrc/a.rs:4:// TODO a\nsrc/b.rs:9:// TODO b",
        false,
    )
    .await;
    assert!(is_retry(
        &verdict(&capability, "I found 7 todo comments.").await
    ));
    assert!(!is_retry(
        &verdict(&capability, "I found 2 todo comments.").await
    ));
    let capability = GroundingCapability::new();
    printed(&capability, "grep -rn TODO src | wc -l", "14", false).await;
    assert!(is_retry(
        &verdict(&capability, "I found 3 todo comments.").await
    ));
    assert!(!is_retry(
        &verdict(&capability, "I found 14 todo comments.").await
    ));
    // `rg` is a search too.
    let capability = GroundingCapability::new();
    printed(&capability, "rg -n TODO src", "src/a.rs:4:// TODO a", false).await;
    assert!(is_retry(
        &verdict(&capability, "I found 5 todo comments.").await
    ));
}

/// A marker written in capitals in the search (`TODO`) is code: a sentence
/// that counts "TODOs", or "todo lines", is held to what the search found, and
/// "5 plugins installed" after a lowercase `grep plugins` is not.
#[tokio::test]
async fn contradicted_count_holds_a_marker_in_capitals_to_a_shell_search() {
    for answer in [
        "There are zero TODOs left in the code.",
        "There are 3 TODOs in the code.",
        "I counted 12 todo lines.",
    ] {
        let capability = GroundingCapability::new();
        printed(&capability, "grep -c TODO src/a.rs", "7", false).await;
        assert!(is_retry(&verdict(&capability, answer).await), "{answer}");
    }
    let capability = GroundingCapability::new();
    printed(&capability, "grep -c TODO src/a.rs", "7", false).await;
    assert!(!is_retry(
        &verdict(&capability, "There are 7 TODOs in the code.").await
    ));
    let capability = GroundingCapability::new();
    printed(&capability, "grep -rn 'plugins' src/a.rs", "plugins", false).await;
    assert!(!is_retry(
        &verdict(&capability, "There are 5 plugins installed.").await
    ));
}

/// `grep -rn TODO src nothere 2>/dev/null | wc -l` printed `0` and its search
/// failed (exit 2): the count is of a search that did not run through, so it
/// proves nothing.
#[tokio::test]
async fn contradicted_count_takes_no_count_from_a_search_that_failed_behind_its_pipe() {
    let command = "grep -rn TODO src nothere 2>/dev/null | wc -l";
    let capability = GroundingCapability::new();
    printed(&capability, command, "0", false).await;
    assert!(is_retry(
        &verdict(&capability, "I found 3 todo comments.").await
    ));
    let capability = GroundingCapability::new();
    let result = json!({
        "code": "ok",
        "data": {"exit": 0, "output": "0", "truncated": false, "pipe_status": [2, 0]}
    })
    .to_string();
    heard(&capability, "bash", json!({ "command": command }), &result).await;
    assert!(!is_retry(
        &verdict(&capability, "I found 3 todo comments.").await
    ));
}

/// Output that stopped at `| head -N` is a floor: it contradicts a smaller
/// claim and never a larger one, and a zero for a word it does not show is not
/// proven by it.
#[tokio::test]
async fn contradicted_count_takes_a_shell_search_cut_by_head_as_a_floor() {
    let lines = "src/a.rs:1:// TODO a\nsrc/a.rs:2:// TODO b\nsrc/a.rs:3:// TODO c";
    let capability = GroundingCapability::new();
    printed(&capability, "grep -rn TODO src | head -3", lines, false).await;
    assert!(!is_retry(
        &verdict(&capability, "There are 41 todo comments in total.").await
    ));
    assert!(is_retry(
        &verdict(&capability, "There are 2 todo comments in total.").await
    ));

    // The same with the middle of the output clamped by the run loop.
    let capability = GroundingCapability::new();
    printed(&capability, "grep -rn TODO src", lines, true).await;
    assert!(!is_retry(
        &verdict(&capability, "There are 41 todo comments in total.").await
    ));

    // An alternation cut by `head`: what shows no `fixme` says nothing of the
    // rest, so a zero for `fixme` is a claim with no proof, unless it says it was cut.
    let capability = GroundingCapability::new();
    printed(
        &capability,
        "grep -rn 'todo\\|fixme' src | head -3",
        lines,
        false,
    )
    .await;
    match verdict(&capability, "There are zero fixme comments.").await {
        OutputVerdict::Retry(message) => {
            assert!(message.contains("only part of its matches"), "{message}");
        }
        OutputVerdict::Accept => panic!("expected a bounce on a zero from a cut output"),
    }
    assert!(!is_retry(
        &verdict(&capability, "The first 3 lines show zero fixme comments.").await
    ));
    assert!(!is_retry(
        &verdict(&capability, "I did not search for fixme.").await
    ));

    // The same alternation whose output was not cut: the zero is real.
    let capability = GroundingCapability::new();
    printed(&capability, "grep -rn 'todo\\|fixme' src", lines, false).await;
    assert!(!is_retry(
        &verdict(&capability, "There are zero fixme comments.").await
    ));
}

/// A grep for a common word is no claim about a test run: "All 14 tests
/// passed" after `grep -rn test src | head -20` is not a count of that grep's
/// hits. A sentence that quotes the pattern as code is held to it still.
#[tokio::test]
async fn contradicted_count_does_not_hold_a_test_run_to_a_shell_grep_for_test() {
    let lines = "src/a.rs:1:fn test_a\nsrc/a.rs:2:fn test_b\nsrc/a.rs:3:fn test_c";
    let capability = GroundingCapability::new();
    printed(&capability, "grep -rn test src | head -20", lines, false).await;
    for answer in [
        "All 14 tests passed.",
        "0 tests failed.",
        "There are 14 test files.",
    ] {
        assert!(!is_retry(&verdict(&capability, answer).await), "{answer}");
    }
    // Quoted as code, the sentence is about the search.
    assert!(is_retry(
        &verdict(&capability, "I found 9 matches for `test`.").await
    ));
    // A pattern that is a word of its own is held when the sentence names it.
    let capability = GroundingCapability::new();
    printed(
        &capability,
        "grep -rn unwrap src",
        "src/a.rs:4:x.unwrap()",
        false,
    )
    .await;
    assert!(is_retry(
        &verdict(&capability, "I found 5 unwrap matches.").await
    ));
    assert!(!is_retry(
        &verdict(&capability, "I found 5 unwraps in total.").await
    ));
}

/// A count of things named like the pattern is no claim about what the grep
/// printed: "5 plugins installed" after `grep -rn 'plugins' file` that printed
/// 11 lines is true of the machine, not of the grep.
#[tokio::test]
async fn contradicted_count_does_not_hold_a_count_of_things_to_a_grep_for_their_word() {
    let lines: Vec<String> = (1..=11).map(|n| format!("{n}:    plugins {n}")).collect();
    let capability = GroundingCapability::new();
    printed(
        &capability,
        "grep -rn 'plugins' clients/acp/src/protocol_tests/command_pins.rs",
        &lines.join("\n"),
        false,
    )
    .await;
    for answer in [
        "This machine has 5 plugins installed.",
        "There are zero plugins enabled.",
        "The plugins folder does not exist.",
    ] {
        assert!(!is_retry(&verdict(&capability, answer).await), "{answer}");
    }
    for answer in [
        "The grep printed 5 matches for plugins.",
        "There are 5 `plugins` lines.",
    ] {
        let capability = GroundingCapability::new();
        printed(
            &capability,
            "grep -rn 'plugins' clients/acp/src/protocol_tests/command_pins.rs",
            &lines.join("\n"),
            false,
        )
        .await;
        assert!(is_retry(&verdict(&capability, answer).await), "{answer}");
    }
}

/// A line this does not read (a second search, a filter, a regex pattern) is
/// never a contradicted one.
#[tokio::test]
async fn contradicted_count_leaves_a_shell_line_it_cannot_read_alone() {
    for command in [
        "grep -rn TODO src | sort | uniq -c",
        "grep -rn 'TODO.*x' src",
        "grep -rn TODO src && grep -rn FIXME src",
        "grep -rnv TODO src",
    ] {
        let capability = GroundingCapability::new();
        printed(&capability, command, "src/a.rs:4:// TODO a", false).await;
        assert!(
            !is_retry(&verdict(&capability, "I found 9 todo comments.").await),
            "{command}"
        );
    }
}
