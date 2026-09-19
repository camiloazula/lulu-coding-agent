/// Whether a shell command looks like a build/test verifier (best-effort, used
/// only to decide whether a "tests pass" claim has any grounding). Matches
/// recognized runner phrases — deliberately NOT a bare "test" substring, so an
/// incidental `grep -rn test src/` or `ls test/` can't masquerade as a test run.
pub(super) fn is_verify_command(cmd: &str) -> bool {
    let c = cmd.to_ascii_lowercase();
    const HINTS: &[&str] = &[
        "cargo test",
        "cargo nextest",
        "cargo build",
        "cargo check",
        "cargo clippy",
        "pytest",
        "tox",
        "go test",
        "go build",
        "npm test",
        "npm run test",
        "npm run build",
        "yarn test",
        "yarn build",
        "pnpm test",
        "pnpm build",
        "jest",
        "vitest",
        "ctest",
        "ninja",
        "gradle",
        "mvn",
        "make",
        "just ",
    ];
    HINTS.iter().any(|h| c.contains(h))
}

/// Whether `path` looks like a test file (cross-language heuristic; no glob dep).
pub(super) fn is_test_path(path: &str) -> bool {
    let lower = path.replace('\\', "/").to_ascii_lowercase();
    if lower.contains("/tests/")
        || lower.contains("/test/")
        || lower.contains("/__tests__/")
        || lower.starts_with("tests/")
        || lower.starts_with("test/")
    {
        return true;
    }
    let file = lower.rsplit('/').next().unwrap_or(&lower);
    file == "tests.rs"
        || file.ends_with("_test.rs")
        || file.ends_with("_tests.rs")
        || file.ends_with("_test.go")
        || file.ends_with("_test.py")
        || file.contains(".test.")
        || file.contains(".spec.")
        || file.starts_with("test_")
        || file == "conftest.py"
}

/// Whether the final answer asserts a code change was made (R5 trigger). Kept
/// tight so it only fires on a clear claim of an APPLIED file edit — bare
/// "i created"/"i wrote" are excluded (they fire on innocent prose like "I
/// created a plan" / "I wrote a brief explanation").
pub(super) fn claims_code_change(lower: &str) -> bool {
    const CLAIMS: &[&str] = &[
        "i edited",
        "i've edited",
        "i have edited",
        "i modified",
        "i've modified",
        "i updated the",
        "i've updated the",
        "i created the file",
        "i created a new file",
        "i wrote the file",
        "i've implemented",
        "i have implemented",
        "made the change",
        "made the changes",
        "applied the change",
        "applied the edit",
        "the change is complete",
        "changes are complete",
    ];
    CLAIMS.iter().any(|c| lower.contains(c))
}

/// Whether the final answer asserts the code works / tests pass (R6 trigger).
pub(super) fn claims_success(lower: &str) -> bool {
    const CLAIMS: &[&str] = &[
        "tests pass",
        "test passes",
        "tests now pass",
        "all tests pass",
        "the tests pass",
        "it works now",
        "it now works",
        "build succeeds",
        "build passes",
        "builds successfully",
        "compiled successfully",
        "compiles cleanly",
        "everything passes",
    ];
    CLAIMS.iter().any(|c| lower.contains(c))
}

/// Whether `sentence` asserts a zero/none count — the R10 trigger, checked
/// per-sentence against a search pattern that actually found hits this turn.
pub(super) fn claims_zero(sentence: &str) -> bool {
    const ZERO_PHRASES: &[&str] = &[
        "0 ",
        "zero ",
        "not found",
        "none found",
        "does not exist",
        "doesn't exist",
    ];
    ZERO_PHRASES.iter().any(|p| sentence.contains(p))
}
