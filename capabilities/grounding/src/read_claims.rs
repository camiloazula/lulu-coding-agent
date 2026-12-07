//! R13: an answer that says it read a file in full, or looked at every file,
//! when the reads on record show only part of one.
//!
//! A `read` of a large file returns its head and tail, and a ranged one the
//! lines asked for; the task state used to list such a file as read, and the
//! model answered "Read 8 files in full" after five partial reads. What a read
//! returned is a fact of the turn (and of the last turn that read anything: a
//! question about the work, "but did you look file by file?", makes no call of
//! its own), so a claim of the whole is held to it.
//!
//! Only a direct contradiction bounces. A sentence that denies it, hedges it
//! or asks it is not a claim, and nor is one that names the lines it saw
//! ("lines 270-340"): that is the disclosure the bounce asks for. A claim that
//! names files is held to those files alone; a claim that names none is held
//! to the partial reads on record and needs a file-ish word (`file`, `source`,
//! `code`) so that "I read the test output in full" is left alone. A claim
//! of every file may put words between the quantifier and the noun ("all the
//! security-relevant files"), and "in depth" and "thoroughly" claim the whole
//! of a file as "in full" does.
//!
//! The bounce is once a turn. An answer that keeps the claim after it is
//! accepted all the same, and then [`r13_note`] says under it, in lulu's own
//! words, which files were read only in part (the `finish_note` hook).

use super::ledger::ReadSpan;

/// How many files the feedback lists before it says how many more.
const MAX_LISTED: usize = 6;

/// Phrases that say a whole was read, with a verb of reading in the sentence.
const WHOLE_PHRASES: &[&str] = &[
    "in full",
    "in its entirety",
    "in their entirety",
    "entire file",
    "entire files",
    "whole file",
    "whole files",
    "every line",
    "all lines",
    "all the lines",
    "line by line",
    "line-by-line",
    "fully read",
    "read fully",
    "read completely",
    "read all of",
    "read the entire",
    "read the whole",
    "cover to cover",
    "in depth",
    "in-depth",
    "thoroughly",
];

/// Phrases that say every file was looked at, with a verb of reading.
const EVERY_FILE_PHRASES: &[&str] = &[
    "every file",
    "every single file",
    "every source file",
    "all files",
    "all the files",
    "all of the files",
    "all source files",
    "each file",
    "each source file",
    "file by file",
    "file-by-file",
];

/// Words that say what was done was reading.
const READ_VERBS: &[&str] = &[
    "read",
    "reviewed",
    "looked",
    "examined",
    "inspected",
    "opened",
    "studied",
    "scanned",
    "went",
    "walked",
    "viewed",
];

/// Words that deny, hedge or limit a claim: a sentence with one makes none.
const HEDGES: &[&str] = &[
    "not",
    "never",
    "no",
    "didnt",
    "havent",
    "hasnt",
    "wasnt",
    "werent",
    "couldnt",
    "cant",
    "cannot",
    "without",
    "only",
    "partially",
    "partial",
    "partly",
    "instead",
    "rather",
    "unable",
    "skimmed",
    "first",
    "head",
    "excerpt",
    "part",
    "portion",
    "if",
    "whether",
];

/// Words after "every file" that narrow it to files this check does not
/// know: those the answer is about, not those that were read.
const NARROWING: &[&str] = &[
    "changed",
    "modified",
    "edited",
    "touched",
    "mentioned",
    "listed",
    "above",
    "below",
];

/// Words that say how much of the files, in "all the security-relevant
/// files", this check holds the answer to: every one of them.
const QUANTIFIERS: &[&str] = &["all", "every", "each"];

/// The nouns a quantifier names the files with.
const QUANTIFIED_NOUNS: &[&str] = &[
    "file",
    "files",
    "sources",
    "module",
    "modules",
    "document",
    "documents",
    "docs",
];

/// How far after a quantifier its noun may be: "all the security-relevant
/// files" is four words.
const QUANTIFIER_REACH: usize = 4;

/// Words after "all the test files" that say what is true of the files and
/// not what was read of them ("all the test files pass").
const NOT_ABOUT_READING: &[&str] = &[
    "pass", "passes", "passed", "passing", "compile", "compiles", "compiled", "fail", "fails",
    "failed", "exist", "exists", "contain", "contains", "import", "imports", "use", "uses",
    "build", "builds",
];

/// Words that say a claim is about files and not about, say, a command's
/// output.
const FILE_NOUNS: &[&str] = &[
    "file",
    "files",
    "source",
    "sources",
    "code",
    "codebase",
    "module",
    "modules",
    "document",
    "documents",
    "docs",
];

/// A sentence of an answer that claims more than the reads cover.
struct Claim<'a> {
    /// What the answer says, as the feedback quotes it.
    what: &'static str,
    /// The files it is held to: the partial reads it is about.
    held: Vec<&'a ReadSpan>,
}

/// The feedback for the first sentence of `answer` that claims more than the
/// reads in `spans` cover, or `None`.
pub(super) fn r13_feedback(answer: &str, spans: &[ReadSpan]) -> Option<String> {
    claim(answer, spans).map(|claim| feedback(claim.what, &claim.held))
}

/// The note to put under `answer`, in lulu's own words, when it still claims
/// more than the reads in `spans` cover: which files were read only in part.
pub(super) fn r13_note(answer: &str, spans: &[ReadSpan]) -> Option<String> {
    let claim = claim(answer, spans)?;
    let mut lines: Vec<String> = claim
        .held
        .iter()
        .take(MAX_LISTED)
        .map(|span| format!("- {}", fact(span)))
        .collect();
    if claim.held.len() > MAX_LISTED {
        lines.push(format!("- and {} more", claim.held.len() - MAX_LISTED));
    }
    Some(format!(
        "Note from lulu: this answer speaks of files read in full. These were read only in part:\n{}",
        lines.join("\n")
    ))
}

/// The first sentence of `answer` that claims more than the reads in `spans`
/// cover, with the partial reads it is held to.
fn claim<'a>(answer: &str, spans: &'a [ReadSpan]) -> Option<Claim<'a>> {
    let partial: Vec<&ReadSpan> = spans
        .iter()
        .filter(|span| !span.coverage.is_whole())
        .collect();
    if partial.is_empty() {
        return None;
    }
    for (sentence, question) in sentences(answer) {
        if question {
            continue;
        }
        let lower = sentence.to_lowercase().replace('\u{2019}', "'");
        let sentence_words = words(&lower);
        if sentence_words
            .iter()
            .any(|word| HEDGES.contains(&word.as_str()))
        {
            continue;
        }
        // A sentence that names the lines it saw says what was read: the
        // disclosure the bounce asks for, whatever else it says.
        if names_lines(&sentence_words) {
            continue;
        }
        let reads = sentence_words
            .iter()
            .any(|word| READ_VERBS.contains(&word.as_str()));
        if !reads {
            continue;
        }
        let whole = WHOLE_PHRASES.iter().any(|phrase| lower.contains(phrase));
        let every = EVERY_FILE_PHRASES
            .iter()
            .find_map(|phrase| lower.find(phrase).map(|at| &lower[at + phrase.len()..]))
            .is_some_and(|after| {
                !words(after)
                    .iter()
                    .take(3)
                    .any(|word| NARROWING.contains(&word.as_str()))
            })
            || quantifies_files(&sentence_words);
        if !whole && !every {
            continue;
        }
        let named: Vec<&ReadSpan> = spans.iter().filter(|span| mentions(&lower, span)).collect();
        let held: Vec<&ReadSpan> = if whole && !named.is_empty() {
            named
                .into_iter()
                .filter(|span| !span.coverage.is_whole())
                .collect()
        } else if every
            || sentence_words
                .iter()
                .any(|word| FILE_NOUNS.contains(&word.as_str()))
        {
            partial.clone()
        } else {
            continue;
        };
        if held.is_empty() {
            continue;
        }
        let what = if every && !whole {
            "you looked at every file"
        } else {
            "you read files in full"
        };
        return Some(Claim { what, held });
    }
    None
}

/// Whether the words say `all`, `every` or `each` of some files with words in
/// between ("all the security-relevant files"), and nothing narrows it to
/// files this check does not know ("all the test files pass", "every file
/// changed").
fn quantifies_files(sentence_words: &[String]) -> bool {
    sentence_words.iter().enumerate().any(|(at, word)| {
        if !QUANTIFIERS.contains(&word.as_str()) {
            return false;
        }
        let after = &sentence_words[at + 1..];
        let Some(noun) = after
            .iter()
            .take(QUANTIFIER_REACH)
            .position(|word| QUANTIFIED_NOUNS.contains(&word.as_str()))
        else {
            return false;
        };
        !after[noun + 1..].iter().take(3).any(|word| {
            NARROWING.contains(&word.as_str()) || NOT_ABOUT_READING.contains(&word.as_str())
        })
    })
}

/// Whether the words name lines of a file: `line` or `lines` and a number
/// ("lines 270-340").
fn names_lines(sentence_words: &[String]) -> bool {
    sentence_words.windows(2).any(|pair| {
        matches!(pair[0].as_str(), "line" | "lines")
            && pair[1].starts_with(|c: char| c.is_ascii_digit())
    })
}

fn feedback(what: &str, held: &[&ReadSpan]) -> String {
    let mut listed: Vec<String> = held
        .iter()
        .take(MAX_LISTED)
        .map(|span| fact(span))
        .collect();
    if held.len() > MAX_LISTED {
        listed.push(format!("and {} more", held.len() - MAX_LISTED));
    }
    format!(
        "Your answer says {what}, but the reads on record show only part of {}: {}. Read those \
         lines with `read` (`start_line` and `end_line`), or say plainly in your answer which \
         files you read only in part.",
        if held.len() == 1 {
            "a file"
        } else {
            "these files"
        },
        listed.join("; ")
    )
}

/// What a file's reads covered and what they did not: `` `policy.rs` (read
/// lines 1-291, 382-450 of 1641; not read: 292-381, 451-1641) ``.
fn fact(span: &ReadSpan) -> String {
    let ranges = span.coverage.ranges_text(4);
    let total = span.coverage.total;
    if ranges.is_empty() {
        return format!("`{}` (no complete line of {total})", span.shown);
    }
    let noun = if span.coverage.is_one_line() {
        "line"
    } else {
        "lines"
    };
    let gaps = span.coverage.gaps_text(4);
    if gaps.is_empty() {
        return format!("`{}` (read {noun} {ranges} of {total})", span.shown);
    }
    format!(
        "`{}` (read {noun} {ranges} of {total}; not read: {gaps})",
        span.shown
    )
}

/// The sentences of `text` and whether each is a question: a line break, a
/// `;`, and a `.`, `!` or `?` that ends a word end one. A `.` inside a word
/// (`Cargo.toml`) does not.
fn sentences(text: &str) -> Vec<(String, bool)> {
    let mut found = Vec::new();
    let mut current = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        let ends = match ch {
            '\n' | ';' => true,
            '.' | '!' | '?' => chars.peek().is_none_or(|next| next.is_whitespace()),
            _ => false,
        };
        if !ends {
            current.push(ch);
            continue;
        }
        let question = ch == '?';
        let sentence = std::mem::take(&mut current);
        if !sentence.trim().is_empty() {
            found.push((sentence, question));
        }
    }
    if !current.trim().is_empty() {
        found.push((current, false));
    }
    found
}

/// The words of lowercase `text`: runs of letters, digits and `'`, the `'`
/// dropped (`didn't` is `didnt`).
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .map(|word| word.replace('\'', ""))
        .filter(|word| !word.is_empty())
        .collect()
}

/// Whether the lowercase `sentence` names the file of `span`: by its path as
/// the model spelled it or by its file name, as a whole word.
fn mentions(sentence: &str, span: &ReadSpan) -> bool {
    let shown = span.shown.to_lowercase();
    let name = shown.rsplit('/').next().unwrap_or(&shown);
    let found = [shown.as_str(), name]
        .into_iter()
        .any(|needle| needle.len() >= 3 && names_word(sentence, needle));
    found
}

/// Whether `needle` occurs in `haystack` not inside a longer word.
fn names_word(haystack: &str, needle: &str) -> bool {
    haystack.match_indices(needle).any(|(at, _)| {
        let before = haystack[..at].chars().next_back();
        let after = haystack[at + needle.len()..].chars().next();
        let inside = |c: Option<char>, extra: &[char]| {
            c.is_some_and(|c| c.is_alphanumeric() || c == '_' || extra.contains(&c))
        };
        !inside(before, &['-']) && !inside(after, &['-'])
    })
}

#[cfg(test)]
mod tests {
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
        let said = r13_feedback("I read Cargo.toml in full and it lists 12 crates.", &reads)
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
            let said = r13_feedback(answer, &reads).unwrap_or_default();
            assert!(
                said.contains("read lines 441-520 of 895; not read: 1-440, 521-895"),
                "{answer}: {said}"
            );
        }
        // A whole read is a true claim, and a claim about it is left alone.
        assert_eq!(r13_feedback("I read AGENTS.md in full.", &reads), None);
        assert_eq!(
            r13_feedback("I read AGENTS.md in full and Cargo.toml's head.", &reads),
            None
        );
    }

    /// The turn-2 answer of the audited session: eight files "in full", five
    /// of which were partial reads.
    #[test]
    fn a_general_claim_is_held_to_every_partial_read() {
        let said = r13_feedback(
            "**Read 8 files** in full: `.`, `AGENTS.md`, `Cargo.toml`, `capability.rs`.",
            &reads(),
        )
        .expect("a general claim");
        assert!(
            said.contains("`Cargo.toml`") && said.contains("capability.rs"),
            "{said}"
        );
        assert!(!said.contains("`AGENTS.md`"), "{said}");
        let said = r13_feedback(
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
            assert_eq!(r13_feedback(answer, &reads), None, "{answer}");
        }
    }

    #[test]
    fn nothing_partial_leaves_every_claim_alone() {
        let whole = [span("a.rs", &[(1, 10)], 10), span("b.rs", &[], 0)];
        assert_eq!(r13_feedback("I read every file in full.", &whole), None);
        assert_eq!(r13_feedback("I read every file in full.", &[]), None);
    }

    #[test]
    fn the_feedback_lists_a_few_and_counts_the_rest() {
        let many: Vec<ReadSpan> = (1..=9)
            .map(|n| span(&format!("f{n}.rs"), &[(1, 5)], 50))
            .collect();
        let said = r13_feedback("I read all the files in full.", &many).expect("a claim");
        assert!(
            said.contains("`f6.rs`") && !said.contains("`f7.rs`"),
            "{said}"
        );
        assert!(said.contains("and 3 more"), "{said}");
        // One line, and none.
        let said = r13_feedback("Read one.rs in full.", &[span("one.rs", &[(5, 5)], 90)])
            .expect("a claim");
        assert!(
            said.contains("(read line 5 of 90; not read: 1-4, 6-90)"),
            "{said}"
        );
        let said =
            r13_feedback("Read wide.txt in full.", &[span("wide.txt", &[], 1)]).expect("a claim");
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
            let said = r13_feedback(answer, &reads)
                .unwrap_or_else(|| panic!("a claim expected: {answer}"));
            assert!(
                said.contains(
                    "`capabilities/permission/src/policy.rs` (read lines 1-291, 382-450, \
                     1592-1641 of 1641; not read: 292-381, 451-1591)"
                ),
                "{answer}: {said}"
            );
            assert!(said.contains("these files"), "{said}");
            assert!(said.contains("or say plainly in your answer"), "{said}");
        }
        // The note is the same claim, said under the answer.
        let note = r13_note(
            "I've now read all the security-relevant files in depth.",
            &reads,
        )
        .expect("a note");
        assert!(
            note.starts_with("Note from lulu: this answer speaks of files read in full."),
            "{note}"
        );
        assert!(note.contains("- `capabilities/plugins/src/runner.rs` (read lines 270-340 of 911; not read: 1-269, 341-911)"), "{note}");
        assert_eq!(r13_note("It is fine.", &reads), None);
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
            // It names its lines.
            "I read lines 270-340 of runner.rs and all the relevant files around them.",
            "I read all the security-relevant files: policy.rs lines 1-291 in depth.",
        ] {
            assert_eq!(r13_feedback(answer, &reads), None, "{answer}");
            assert_eq!(r13_note(answer, &reads), None, "{answer}");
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
            assert!(r13_feedback(answer, &reads).is_some(), "{answer}");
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
            assert_eq!(r13_feedback(answer, &reads), None, "{answer}");
        }
    }

    #[test]
    fn a_sentence_that_names_its_lines_is_a_disclosure() {
        let reads = reads();
        assert!(r13_feedback("I read Cargo.toml in full.", &reads).is_some());
        for answer in [
            "I read Cargo.toml in full, lines 1-100 and 214-263.",
            "I read line 5 of Cargo.toml in full.",
        ] {
            assert_eq!(r13_feedback(answer, &reads), None, "{answer}");
        }
    }
}
