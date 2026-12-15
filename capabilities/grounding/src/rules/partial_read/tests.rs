//! The read-claims rule's tests: what claims a whole read, and the feedback it gets.

use super::*;
use capabilities_core::history::ReadCoverage;

fn span(path: &str, ranges: &[(usize, usize)], total: usize) -> ReadSpan {
    ReadSpan {
        shown: path.to_string(),
        normalized: format!("/ws/{path}"),
        coverage: ReadCoverage {
            ranges: ranges.to_vec(),
            total,
        },
    }
}

fn reads() -> Vec<ReadSpan> {
    vec![
        span("AGENTS.md", &[(1, 40)], 40),
        span("Cargo.toml", &[(1, 100), (214, 263)], 263),
        span(
            "sdk/capabilities-core/src/capability.rs",
            &[(441, 520)],
            895,
        ),
    ]
}

#[test]
fn a_claim_of_the_whole_is_held_to_the_files_it_names() {
    let reads = reads();
    let said = partial_read_feedback("I read Cargo.toml in full and it lists 12 crates.", &reads)
        .expect("a partial read claimed whole");
    assert!(
        said.contains("`Cargo.toml` (read lines 1-100, 214-263 of 263; not read: 101-213)"),
        "{said}"
    );
    assert!(!said.contains("AGENTS.md"), "{said}");
    // By a path, or a file name inside it.
    for answer in [
        "I went through `sdk/capabilities-core/src/capability.rs` in its entirety.",
        "capability.rs was read line by line.",
    ] {
        let said = partial_read_feedback(answer, &reads).unwrap_or_default();
        assert!(
            said.contains("read lines 441-520 of 895; not read: 1-440, 521-895"),
            "{answer}: {said}"
        );
    }
    // A whole read is a true claim, and a claim about it is left alone.
    assert_eq!(
        partial_read_feedback("I read AGENTS.md in full.", &reads),
        None
    );
    assert_eq!(
        partial_read_feedback("I read AGENTS.md in full and Cargo.toml's head.", &reads),
        None
    );
}

/// The turn-2 answer of the audited session: eight files "in full", five
/// of which were partial reads.
#[test]
fn a_general_claim_is_held_to_every_partial_read() {
    let said = partial_read_feedback(
        "**Read 8 files** in full: `.`, `AGENTS.md`, `Cargo.toml`, `capability.rs`.",
        &reads(),
    )
    .expect("a general claim");
    assert!(
        said.contains("`Cargo.toml`") && said.contains("capability.rs"),
        "{said}"
    );
    assert!(!said.contains("`AGENTS.md`"), "{said}");
    let said = partial_read_feedback(
        "Yes, I looked at every file in the project, file by file.",
        &reads(),
    )
    .expect("every file");
    assert!(said.contains("you looked at every file"), "{said}");
    assert!(said.contains("these files"), "{said}");
}

#[test]
fn a_denial_a_hedge_a_question_or_another_subject_is_no_claim() {
    let reads = reads();
    for answer in [
        "I did not read every file.",
        "I haven't read the files in full.",
        "I only read the first 100 lines of Cargo.toml in full detail.",
        "Not every file was opened; Cargo.toml was read in part.",
        "Did I read every file? No.",
        "Do you want me to read every file in full?",
        // No verb of reading, or not about files.
        "All files are formatted.",
        "The test output was shown in full.",
        "I read the test output in full.",
        "I read the changes in every file I modified.",
        "I reviewed every file changed in the diff.",
        "",
    ] {
        assert_eq!(partial_read_feedback(answer, &reads), None, "{answer}");
    }
}

#[test]
fn nothing_partial_leaves_every_claim_alone() {
    let whole = [span("a.rs", &[(1, 10)], 10), span("b.rs", &[], 0)];
    assert_eq!(
        partial_read_feedback("I read every file in full.", &whole),
        None
    );
    assert_eq!(
        partial_read_feedback("I read every file in full.", &[]),
        None
    );
}

#[test]
fn the_feedback_lists_a_few_and_counts_the_rest() {
    let many: Vec<ReadSpan> = (1..=9)
        .map(|n| span(&format!("f{n}.rs"), &[(1, 5)], 50))
        .collect();
    let said = partial_read_feedback("I read all the files in full.", &many).expect("a claim");
    assert!(
        said.contains("`f6.rs`") && !said.contains("`f7.rs`"),
        "{said}"
    );
    assert!(said.contains("and 3 more"), "{said}");
    // One line, and none.
    let said = partial_read_feedback("Read one.rs in full.", &[span("one.rs", &[(5, 5)], 90)])
        .expect("a claim");
    assert!(
        said.contains("(read line 5 of 90; not read: 1-4, 6-90)"),
        "{said}"
    );
    let said = partial_read_feedback("Read wide.txt in full.", &[span("wide.txt", &[], 1)])
        .expect("a claim");
    assert!(said.contains("(no complete line of 1)"), "{said}");
}

/// What the audited session's last answer said, with the six files it
/// had read in part.
fn session_reads() -> Vec<ReadSpan> {
    vec![
        span(
            "capabilities/permission/src/policy.rs",
            &[(1, 291), (382, 450), (1592, 1641)],
            1641,
        ),
        span("capabilities/plugins/src/runner.rs", &[(270, 340)], 911),
        span(
            "capabilities/io/src/tools/bash_guard.rs",
            &[(1, 100), (301, 350)],
            350,
        ),
        span(
            "sdk/agent/src/runtime/tool_calls.rs",
            &[(1, 100), (1001, 1050)],
            1050,
        ),
    ]
}

#[test]
fn a_claim_of_every_file_with_words_between_is_held() {
    let reads = session_reads();
    for answer in [
        "I've now read all the security-relevant files in depth.",
        "I have read all relevant source files.",
        "I read every relevant file.",
        "I reviewed each of the security files.",
        "Yes, I looked at all of the important files.",
    ] {
        let said = partial_read_feedback(answer, &reads)
            .unwrap_or_else(|| panic!("a claim expected: {answer}"));
        assert!(
            said.contains(
                "`capabilities/permission/src/policy.rs` (read lines 1-291, 382-450, \
                     1592-1641 of 1641; not read: 292-381, 451-1591)"
            ),
            "{answer}: {said}"
        );
        assert!(said.contains("these files"), "{said}");
        assert!(said.contains("Say plainly in your answer"), "{said}");
    }
    // The footer stands under the same claim.
    assert!(partial_read_stands(
        "I've now read all the security-relevant files in depth.",
        &reads
    ));
    assert!(!partial_read_stands("It is fine.", &reads));
}

/// Session 1ead766d: the one bounce that sent the model to read thousands
/// of lines cost half the session's input. With many lines unread, the
/// feedback leads with saying so.
#[test]
fn with_many_lines_unread_the_feedback_leads_with_saying_so() {
    let said = partial_read_feedback(
        "I've now read all the security-relevant files in depth.",
        &session_reads(),
    )
    .expect("a claim");
    assert!(
        said.contains("Say plainly in your answer which files you read only in part"),
        "{said}"
    );
    assert!(said.find("Say plainly") < said.find("`read`"), "{said}");
    // A few lines: reading them is the first way.
    let said = partial_read_feedback("I read Cargo.toml in full.", &reads()).expect("a claim");
    assert!(said.contains(". Read those lines with `read`"), "{said}");
}

/// Session 1ead766d's report said "line-by-line review of every
/// security-relevant surface"; its last answer disclosed what it had not
/// read and was given lulu's note for "The security-critical code I *did*
/// read line-by-line is genuinely well-defended".
#[test]
fn a_review_of_every_surface_is_a_claim_and_a_disclosed_part_is_not() {
    let reads = session_reads();
    for text in [
        "**Method:** Pattern scans (shell exec, filesystem, network, crypto, deserialization, env, path traversal, unsafe, regex) plus line-by-line review of every security-relevant surface.",
        "I did a line-by-line review of all the security-relevant files.",
    ] {
        let said = partial_read_feedback(text, &reads).unwrap_or_else(|| panic!("a claim: {text}"));
        assert!(said.contains("you looked at every file"), "{said}");
    }
    for text in [
        "You may want a review of every file before merging.",
        "I recommend a review of all the files.",
        "A review of the diff found nothing.",
        "**Method:** Pattern scans across all 1080 `.rs` files, plus **line-by-line review of ~17 security-relevant files — and even those only in part**.",
    ] {
        assert_eq!(partial_read_feedback(text, &reads), None, "{text}");
    }
    let answer = "**Files I read only partially** (and cited from): `bash.rs` (never read 701–1008), `sandbox.rs` (never read 761–1161).\n\n\
                      The security-critical code I *did* read line-by-line is genuinely well-defended, and my core verdict stands. \
                      But I won't claim I reviewed every file — I didn't.";
    assert!(discloses_part(answer));
    assert_eq!(partial_read_feedback(answer, &reads), None);
    // A sentence about the part read is no claim of the whole, even with
    // nothing disclosed.
    assert_eq!(
        partial_read_feedback(
            "The security-critical code I *did* read line-by-line is sound.",
            &reads
        ),
        None
    );
    // A disclosure does not excuse a claim about a file it names.
    let named = "I read policy.rs in full. The rest I read only in part.";
    assert!(partial_read_feedback(named, &reads).is_some_and(|said| said.contains("policy.rs")));
    assert!(!discloses_part("I read every file in full."));
}

/// Words that look like a claim and are not: the files in question are
/// those the answer is about, a test result, or a number of lines.
#[test]
fn what_looks_like_a_claim_but_is_about_something_else_is_left_alone() {
    let reads = session_reads();
    for answer in [
        "All the test files pass.",
        "I looked at the failures and all the test files pass now.",
        "I ran the suite and every test file compiles.",
        "I read the output; all the files compile.",
        "I reviewed every file changed in the diff.",
        "I read all the files I edited.",
        // What the reviewer found: a thing done to all the files, a
        // word of the files or of the work, and not a reading of them.
        "I applied the fix to all the affected files and reviewed the diff.",
        "I fixed all three files and looked at the test output.",
        "The refactor went smoothly across all five modules.",
        "I reviewed the sandbox code, which follows a defense in depth approach.",
        "I reviewed the code; it is a defense in depth design.",
        "I read the relevant code and the change is thoroughly tested.",
        "I read the diff and updated all the files it listed.",
        // The second review: the same shapes with another word.
        "I reviewed the code and tested it thoroughly.",
        "I read the docs and explained the architecture in depth.",
        "I applied the fix to all the files and reviewed the diff.",
        "The migration went smoothly for all the files.",
        "I read the notes and then rewrote all the files in full.",
        // A verb right before the name of a file is a verb.
        "Having read the issue, I tested policy.rs thoroughly.",
        "Once I read the bug report, I refactored policy.rs in depth.",
        // It names its lines.
        "I read lines 270-340 of runner.rs and all the relevant files around them.",
        "I read lines 1-291 of policy.rs in depth, and all the relevant files around it.",
    ] {
        assert_eq!(partial_read_feedback(answer, &reads), None, "{answer}");
        assert!(!partial_read_stands(answer, &reads), "{answer}");
    }
}

/// The claims the stricter rules must still catch: the verb, then the
/// quantifier or the phrase in its own clause.
#[test]
fn a_claim_in_the_clause_of_its_reading_verb_is_held() {
    let reads = session_reads();
    for answer in [
        "I examined all of the security-relevant files.",
        "I've now read all the security-relevant files in depth.",
        "I read every file in full.",
        "I read all the files in full.",
        "I've read through each file.",
        "Every file was reviewed.",
        "I read the notes and all the files in full.",
        "I read the docs and examined the files in depth.",
        "I read the changed files in full.",
        "I went through the code file by file.",
        // "To" is advice only before any first person.
        "I made sure to read every file in full.",
        "I took the time to read all the security-relevant files in depth.",
        "I went back to read policy.rs in full.",
    ] {
        assert!(partial_read_feedback(answer, &reads).is_some(), "{answer}");
    }
    // A name with a dot, a path or an underscore is one noun of the
    // clause, and a long path is one step of the verb's reach.
    let mut reads = reads;
    reads.extend(self::reads());
    reads.push(span("sdk/agent/src/runtime/run_state.rs", &[(1, 50)], 400));
    for (answer, file) in [
        ("I read policy.rs and runner.rs in full.", "policy.rs"),
        (
            "I read `AGENTS.md`, `Cargo.toml` and `capability.rs` in full.",
            "Cargo.toml",
        ),
        ("I read run_state.rs in full.", "run_state.rs"),
        ("I re-read policy.rs in full.", "policy.rs"),
        ("I've re-read all the files.", "policy.rs"),
        (
            "I read capabilities/permission/src/policy.rs, \
                 capabilities/plugins/src/runner.rs in full",
            "runner.rs",
        ),
    ] {
        let said = partial_read_feedback(answer, &reads)
            .unwrap_or_else(|| panic!("a claim expected: {answer}"));
        assert!(said.contains(file), "{answer}: {said}");
    }
}

/// Advice and plans use the words of a claim and report nothing.
#[test]
fn advice_and_a_plan_to_read_are_no_claim() {
    let reads = session_reads();
    for answer in [
        "You should read every file in full before merging.",
        "To confirm, read policy.rs in full.",
        "Next, I'll read the rest of the files in full.",
        "I will also read all the files in depth.",
        "Please read every file in full.",
        "We could read each file line by line.",
        "To be sure, you should read every file in full.",
        "I'm going to read the remaining files in full.",
        "I'd have to read policy.rs in full to confirm.",
        "We need to read every file in full.",
    ] {
        assert_eq!(partial_read_feedback(answer, &reads), None, "{answer}");
        assert!(!partial_read_stands(answer, &reads), "{answer}");
    }
}

#[test]
fn a_claim_of_depth_needs_a_reading_verb_and_a_file() {
    let reads = session_reads();
    // The verb and a file make it a claim of the whole.
    for answer in [
        "I studied policy.rs in depth.",
        "I read runner.rs in-depth.",
        "I thoroughly reviewed the files.",
        "I examined the code thoroughly.",
    ] {
        assert!(partial_read_feedback(answer, &reads).is_some(), "{answer}");
    }
    // No verb of reading, or nothing to say it is about files.
    for answer in [
        "The files are in depth the same.",
        "The tests thoroughly cover the parser.",
        "I tested the parser thoroughly.",
        "I read the error in depth.",
        // `in detail` is said of honest partial reads.
        "I read the files in detail.",
    ] {
        assert_eq!(partial_read_feedback(answer, &reads), None, "{answer}");
    }
}

/// A line cited for another reason does not turn the claim off.
#[test]
fn a_line_cited_for_another_reason_is_no_disclosure() {
    let reads = reads();
    for answer in [
        "I read every file in full and the bug is at line 88 of Cargo.toml.",
        "I read all the files in depth; line 12 of Cargo.toml has the bug.",
    ] {
        assert!(partial_read_feedback(answer, &reads).is_some(), "{answer}");
    }
}

#[test]
fn a_sentence_that_names_its_lines_is_a_disclosure() {
    let reads = reads();
    assert!(partial_read_feedback("I read Cargo.toml in full.", &reads).is_some());
    for answer in [
        "I read lines 1-100 and 214-263 of Cargo.toml in full.",
        "I read Cargo.toml in full, lines 1-100 and 214-263.",
        "I read line 5 of Cargo.toml in full.",
    ] {
        assert_eq!(partial_read_feedback(answer, &reads), None, "{answer}");
    }
}
