//! The dogfood gate: lulu, running the configured model on
//! this repository, answers "which crates keep a long conversation within the
//! model's context window" by naming both the context budget's crate
//! (`context-store`, or `capabilities-core`, which re-exports it) and the
//! compaction capability.
//!
//! It needs a model, so it is `#[ignore]`d and runs by hand; its output goes
//! in the pull request, not in CI:
//!
//! ```text
//! just dogfood 3
//! ```
//!
//! Each run asks the question one-shot (`lulu -1`) in a throwaway copy of the
//! files git tracks here, never in this repository, and with
//! `--permission-mode manual`: one-shot denies every approval, so the model
//! can read and search but not write or run `bash`, whatever mode is
//! configured (#71). A small model is not deterministic, so `DOGFOOD_RUNS` repeats
//! the question (once by default) and the test passes only when every run
//! did. `MODEL=provider:id` overrides the model in `~/.lulu/config.yaml`, for
//! example a local server behind the `openai` provider's `base_url`. Each run
//! is saved as a session like any other one-shot.

mod common;

use std::path::PathBuf;
use std::process::Command;

const QUESTION: &str = "which crates keep a long conversation within the model's context window";

/// What an answer is missing to pass, empty when it passes. Case-insensitive;
/// the budget's crate may be named as `context-store`, where it lives, or as
/// `capabilities-core`, which re-exports it, with a hyphen or an underscore.
fn missing_from(answer: &str) -> Vec<&'static str> {
    let lower = answer.to_lowercase();
    let mut missing = Vec::new();
    let budget_crates = [
        "context-store",
        "context_store",
        "capabilities-core",
        "capabilities_core",
    ];
    if !budget_crates.iter().any(|name| lower.contains(name)) {
        missing.push("context-store");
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
    let repository: PathBuf = [env!("CARGO_MANIFEST_DIR"), "..", ".."].iter().collect();

    let mut passed = 0;
    for run in 1..=runs {
        println!("── run {run}/{runs}: {QUESTION}");
        // A fresh copy per run, so one run's leftovers never reach the next.
        let workspace = common::tracked_workspace(&repository);
        let root = workspace
            .path()
            .canonicalize()
            .expect("the run's workspace");
        let mut lulu = Command::new(env!("CARGO_BIN_EXE_lulu"));
        if let Some(model) = &model {
            lulu.args(["-m", model]);
        }
        let output = lulu
            .args(["--permission-mode", "manual", "-1", QUESTION])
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
    assert!(missing_from("The budget lives in `context-store`; see compaction.").is_empty());
    assert!(missing_from("CONTEXT_STORE and the Compaction capability").is_empty());
    assert_eq!(
        missing_from("capability-memory owns sessions"),
        ["context-store", "compaction"]
    );
    assert_eq!(
        missing_from("capabilities-core holds the budget"),
        ["compaction"]
    );
    assert_eq!(
        missing_from("context-store holds the budget"),
        ["compaction"]
    );
}

#[test]
fn a_run_workspace_holds_exactly_the_tracked_files() {
    let repository = tempfile::tempdir().expect("a temporary repository");
    let root = repository.path();
    let git = |args: &[&str]| {
        let status = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .status()
            .expect("run git");
        assert!(status.success(), "git {args:?} failed");
    };
    let write = |path: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("create the parent");
        std::fs::write(path, "content").expect("write a file");
    };
    git(&["init", "-q"]);
    for path in ["Cargo.toml", "sdk/agent/src/lib.rs", "gone.rs"] {
        write(path);
    }
    git(&["add", "Cargo.toml", "sdk/agent/src/lib.rs", "gone.rs"]);
    std::fs::remove_file(root.join("gone.rs")).expect("delete a tracked file");
    for path in [
        "untracked.rs",
        "target/debug/lulu",
        ".lulu/sessions/x.json",
        ".claude/worktrees/w/a.rs",
    ] {
        write(path);
    }

    let workspace = common::tracked_workspace(root);
    let copied = |path: &str| workspace.path().join(path).exists();
    assert!(copied("Cargo.toml") && copied("sdk/agent/src/lib.rs"));
    for left_out in [
        "gone.rs",
        "untracked.rs",
        "target",
        ".git",
        ".lulu",
        ".claude",
    ] {
        assert!(!copied(left_out), "{left_out} must not be copied");
    }
    assert!(!workspace.path().starts_with(root));
}
