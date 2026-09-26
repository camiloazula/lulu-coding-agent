//! The dogfood gate (roadmap check 7): lulu, running the configured model on
//! this repository, answers "which crates keep a long conversation within the
//! model's context window" by naming both the context budget in
//! `capabilities-core` and the compaction capability.
//!
//! It needs a model, so it is `#[ignore]`d and runs by hand; its output goes
//! in the pull request, not in CI:
//!
//! ```text
//! just dogfood 3
//! ```
//!
//! Each run asks the question one-shot (`lulu -1`) from the repository root.
//! One-shot denies every approval, so the model can read and search but not
//! run `bash`. A small model is not deterministic, so `DOGFOOD_RUNS` repeats
//! the question (once by default) and the test passes only when every run
//! did. `MODEL=provider:id` overrides the model in `~/.lulu/config.yaml`, for
//! example a local server behind the `openai` provider's `base_url`. Each run
//! is saved as a session like any other one-shot.

#![allow(
    clippy::expect_used,
    reason = "a manual gate: a failed step should fail it loudly"
)]

use std::path::PathBuf;
use std::process::Command;

const QUESTION: &str = "which crates keep a long conversation within the model's context window";

/// What an answer is missing to pass, empty when it passes. Case-insensitive;
/// the budget's crate may be written with a hyphen or an underscore.
fn missing_from(answer: &str) -> Vec<&'static str> {
    let lower = answer.to_lowercase();
    let mut missing = Vec::new();
    if !lower.contains("capabilities-core") && !lower.contains("capabilities_core") {
        missing.push("capabilities-core");
    }
    if !lower.contains("compaction") {
        missing.push("compaction");
    }
    missing
}

#[test]
#[ignore = "needs a model; run with `just dogfood`"]
fn dogfood() {
    let runs: usize = std::env::var("DOGFOOD_RUNS")
        .ok()
        .and_then(|runs| runs.parse().ok())
        .unwrap_or(1);
    let model = std::env::var("MODEL")
        .ok()
        .filter(|model| !model.is_empty());
    let root: PathBuf = [env!("CARGO_MANIFEST_DIR"), "..", ".."].iter().collect();

    let mut passed = 0;
    for run in 1..=runs {
        println!("── run {run}/{runs}: {QUESTION}");
        let mut lulu = Command::new(env!("CARGO_BIN_EXE_lulu"));
        if let Some(model) = &model {
            lulu.args(["-m", model]);
        }
        let output = lulu
            .args(["-1", QUESTION])
            .current_dir(&root)
            .output()
            .expect("run lulu");
        // Since one-shot keeps rejected drafts off stdout, stdout is the
        // answer; stderr carries notices and errors.
        let answer = String::from_utf8_lossy(&output.stdout);
        print!("{answer}");
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
        let missing = missing_from(&answer);
        if output.status.success() && missing.is_empty() {
            println!("── run {run}: PASS");
            passed += 1;
        } else if missing.is_empty() {
            println!("── run {run}: FAIL (lulu exited {})", output.status);
        } else {
            println!("── run {run}: FAIL (missing: {})", missing.join(" "));
        }
    }
    println!("── dogfood: {passed}/{runs} passed");
    assert_eq!(passed, runs, "dogfood: {passed}/{runs} passed");
}

#[test]
fn an_answer_passes_only_when_it_names_both_crates() {
    assert!(missing_from("The budget lives in `capabilities-core`; see compaction.").is_empty());
    assert!(missing_from("CAPABILITIES_CORE and the Compaction capability").is_empty());
    assert_eq!(
        missing_from("capability-memory owns sessions"),
        ["capabilities-core", "compaction"]
    );
    assert_eq!(
        missing_from("capabilities-core holds the budget"),
        ["compaction"]
    );
}
