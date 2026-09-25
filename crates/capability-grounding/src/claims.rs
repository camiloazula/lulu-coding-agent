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
/// The `0` must start a number: "10 matches" is not a zero claim.
pub(super) fn claims_zero(sentence: &str) -> bool {
    const ZERO_PHRASES: &[&str] = &[
        "zero ",
        "not found",
        "none found",
        "does not exist",
        "doesn't exist",
    ];
    let bare_zero = sentence
        .match_indices("0 ")
        .any(|(at, _)| !sentence[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '.'));
    bare_zero || ZERO_PHRASES.iter().any(|p| sentence.contains(p))
}

/// The counts `sentence` claims for `pattern`: every whole number followed
/// by a count noun ("12 matches", "appears 4 times") or by the pattern itself
/// ("5 `unwrap(` calls"). Both arguments are lowercase. A number that names a
/// position rather than a count ("line 12 matches", "the first 3 hits") is
/// not a claim.
pub(super) fn claimed_counts(sentence: &str, pattern: &str) -> Vec<usize> {
    const COUNT_NOUNS: &[&str] = &[
        "match",
        "matches",
        "hit",
        "hits",
        "occurrence",
        "occurrences",
        "instance",
        "instances",
        "result",
        "results",
        "usage",
        "usages",
        "reference",
        "references",
        "time",
        "times",
    ];
    const POSITION_WORDS: &[&str] = &["line", "lines", "first", "top", "last", "page"];
    let bytes = sentence.as_bytes();
    let mut counts = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if !bytes[at].is_ascii_digit() {
            at += 1;
            continue;
        }
        let start = at;
        while at < bytes.len() && bytes[at].is_ascii_digit() {
            at += 1;
        }
        let before = &sentence[..start];
        let glued = before.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '.' || c == '_');
        let next = sentence[at..].chars().next();
        let ends_number = next.is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '.' || c == '_'));
        let positional = before
            .split_whitespace()
            .next_back()
            .is_some_and(|word| POSITION_WORDS.contains(&word));
        if glued || !ends_number || positional {
            continue;
        }
        let Ok(number) = sentence[start..at].parse::<usize>() else {
            continue;
        };
        let rest = sentence[at..]
            .trim_start()
            .trim_start_matches(['`', '"', '\'']);
        let noun: String = rest.chars().take_while(char::is_ascii_alphabetic).collect();
        if (!pattern.is_empty() && rest.starts_with(pattern))
            || COUNT_NOUNS.contains(&noun.as_str())
        {
            counts.push(number);
        }
    }
    counts
}
