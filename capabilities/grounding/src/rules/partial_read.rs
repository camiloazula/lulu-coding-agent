//! The partial-read rule: an answer that says it read a file in full, or looked
//! at every file, when the reads on record show only part of one.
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
//! of a file as "in full" does. Every such phrase counts only inside the
//! clause of a verb of reading, with no other verb between ("I applied the fix
//! to all the files and reviewed the diff" claims nothing). A name of a file
//! is one noun whatever it holds. Advice and plans ("you should read", "to
//! confirm, read", "I'll read") report nothing and are no claim.
//!
//! A text that says which files it read only in part ("even those only in
//! part", "never read 701-1008", "grep-scanned only": [`discloses_part`]) is
//! held only to the files it names; so is a sentence about the part that was
//! read ("the code I *did* read line-by-line is sound"). The noun "review"
//! said of the work is a reading ("line-by-line review of every
//! security-relevant surface").
//!
//! The bounce is once a turn. An answer that keeps the claim after it is
//! accepted all the same, and then the coverage footer says under it, in
//! lulu's own words, which files were read only in part (the `finish_note`
//! hook, [`partial_read_stands`]).

use crate::ledger::reads::ReadSpan;
use crate::read_claims::{
    advises_reading, claims_depth, claims_phrase, names_lines, quantifies_files,
    restricts_to_what_was_read, sentences, tokens, words, EVERY_FILE_PHRASES, FILE_NOUNS, HEDGES,
    PHRASE_REACH, VERB_REACH, WHOLE_PHRASES,
};

/// How many files the feedback lists before it says how many more.
const MAX_LISTED: usize = 6;

/// How many unread lines make the feedback lead with saying what was read
/// in part rather than with reading the rest.
const MANY_UNREAD_LINES: usize = 300;

/// Phrases that say some files were read only in part: a text with one has
/// told the reader what it did not read, and a claim in it that names no
/// file ("the code I did read line-by-line is sound") is not held to every
/// partial read. Session 1ead766d's last answer said "I read ~17 files
/// line-by-line, and even those only in part" and listed them, and was
/// still given lulu's note.
const PART_DISCLOSURES: &[&str] = &[
    "only in part",
    "read in part",
    "only partially",
    "partially read",
    "read partially",
    "partial read",
    "only part of",
    "only parts of",
    "only portions",
    "never read",
    "did not read every",
    "didnt read every",
    "not read every",
    "not read line-by-line",
    "not read line by line",
    "grep-scanned",
    "grep only",
    "only grep",
    "scanned only",
    "only scanned",
];

/// Whether `text` says some files were read only in part
/// ([`PART_DISCLOSURES`]).
pub(crate) fn discloses_part(text: &str) -> bool {
    let lower = text
        .to_lowercase()
        .replace(['*', '_'], "")
        .replace(['\u{2019}', '\''], "");
    PART_DISCLOSURES.iter().any(|phrase| lower.contains(phrase))
}

/// A sentence of an answer that claims more than the reads cover.
pub(crate) struct Claim<'a> {
    /// What the answer says, as the feedback quotes it.
    pub(crate) what: &'static str,
    /// The files it is held to: the partial reads it is about.
    pub(crate) held: Vec<&'a ReadSpan>,
    /// The sentence that says it, as written.
    pub(crate) sentence: String,
}

/// The feedback for the first sentence of `answer` that claims more than the
/// reads in `spans` cover, or `None`.
pub(crate) fn partial_read_feedback(answer: &str, spans: &[ReadSpan]) -> Option<String> {
    claim(answer, spans, discloses_part(answer)).map(|claim| feedback(claim.what, &claim.held))
}

/// Whether `answer` still claims more than the reads in `spans` cover: what
/// the coverage footer is put under it for.
pub(crate) fn partial_read_stands(answer: &str, spans: &[ReadSpan]) -> bool {
    claim(answer, spans, discloses_part(answer)).is_some()
}

/// The first sentence of `text` that claims more than the reads in `spans`
/// cover, with the partial reads it is held to. When the text `disclosed`
/// which files were read in part ([`discloses_part`]), a claim that names no
/// file is not held.
pub(crate) fn claim<'a>(text: &str, spans: &'a [ReadSpan], disclosed: bool) -> Option<Claim<'a>> {
    let partial: Vec<&ReadSpan> = spans
        .iter()
        .filter(|span| !span.coverage.is_whole())
        .collect();
    if partial.is_empty() {
        return None;
    }
    for (sentence, question) in sentences(text) {
        if question {
            continue;
        }
        let lower = sentence
            .to_lowercase()
            .replace('\u{2019}', "'")
            .replace("'ll", " will");
        if advises_reading(&lower) {
            continue;
        }
        let sentence_words = words(&lower);
        if sentence_words
            .iter()
            .any(|word| HEDGES.contains(&word.as_str()))
        {
            continue;
        }
        let tokens = tokens(&lower);
        // A sentence that names the lines it saw says what was read: the
        // disclosure the bounce asks for, whatever else it says.
        if names_lines(&tokens) {
            continue;
        }
        let whole = WHOLE_PHRASES
            .iter()
            .any(|phrase| claims_phrase(&tokens, phrase, PHRASE_REACH, false))
            || claims_depth(&tokens);
        let every = EVERY_FILE_PHRASES
            .iter()
            .any(|phrase| claims_phrase(&tokens, phrase, VERB_REACH, true))
            || quantifies_files(&tokens);
        if !whole && !every {
            continue;
        }
        let named: Vec<&ReadSpan> = spans.iter().filter(|span| mentions(&lower, span)).collect();
        let held: Vec<&ReadSpan> = if whole && !named.is_empty() {
            named
                .into_iter()
                .filter(|span| !span.coverage.is_whole())
                .collect()
        } else if disclosed || restricts_to_what_was_read(&tokens) {
            continue;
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
        return Some(Claim {
            what,
            held,
            sentence: sentence.trim().to_string(),
        });
    }
    None
}

/// What [`fact`] says of each of the first [`MAX_LISTED`] of `held`, and how
/// many more.
pub(crate) fn facts(held: &[&ReadSpan]) -> Vec<String> {
    let mut listed: Vec<String> = held
        .iter()
        .take(MAX_LISTED)
        .map(|span| fact(span))
        .collect();
    if held.len() > MAX_LISTED {
        listed.push(format!("and {} more", held.len() - MAX_LISTED));
    }
    listed
}

fn feedback(what: &str, held: &[&ReadSpan]) -> String {
    let listed = facts(held);
    let which = if held.len() == 1 {
        "a file"
    } else {
        "these files"
    };
    let listed = listed.join("; ");
    let unread: usize = held
        .iter()
        .flat_map(|span| span.coverage.gaps())
        .map(|(from, to)| to + 1 - from)
        .sum();
    if unread > MANY_UNREAD_LINES {
        // Reading it all is a long way round: session 1ead766d spent half of
        // its input on the one bounce that sent it to read the rest.
        return format!(
            "Your answer says {what}, but the reads on record show only part of {which}: \
             {listed}. Say plainly in your answer which files you read only in part, and which \
             lines (the {unread} lines not read are too many to read now), or read the few \
             lines a claim rests on with `read` (`start_line` and `end_line`)."
        );
    }
    format!(
        "Your answer says {what}, but the reads on record show only part of {which}: {listed}. \
         Read those lines with `read` (`start_line` and `end_line`), or say plainly in your \
         answer which files you read only in part."
    )
}

/// What a file's reads covered and what they did not: `` `policy.rs` (read
/// lines 1-291, 382-450 of 1641; not read: 292-381, 451-1641) ``.
pub(crate) fn fact(span: &ReadSpan) -> String {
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
mod tests;
