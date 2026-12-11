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
//! hook, [`r13_stands`]).

use super::ledger::ReadSpan;

/// How many files the feedback lists before it says how many more.
const MAX_LISTED: usize = 6;

/// How many unread lines make the feedback lead with saying what was read
/// in part rather than with reading the rest.
const MANY_UNREAD_LINES: usize = 300;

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
    "re-read",
    "reread",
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
    "surface",
    "surfaces",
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

/// How far before a quantifier its reading verb may be: "I read all the
/// files", "I looked at all of the important files".
const VERB_REACH: usize = 6;

/// How far before "in full" or "in depth" its reading verb may be: "I studied
/// the security files in depth".
const PHRASE_REACH: usize = 9;

/// Words that make what is said about the files a thing done to them, not a
/// reading: "I applied the fix to all the files". Between the verb of reading
/// and the claimed phrase they are another verb, and end the claim; right
/// before a noun for files ("the changed files") they are an adjective and do
/// not. Next to the files they narrow the claim to files this check does not
/// know.
const NOT_READING: &[&str] = &[
    "fixed",
    "fixes",
    "fix",
    "applied",
    "updated",
    "changed",
    "modified",
    "edited",
    "renamed",
    "added",
    "removed",
    "deleted",
    "wrote",
    "written",
    "created",
    "ran",
    "run",
    "tested",
    "explained",
    "described",
    "summarized",
    "summarised",
    "discussed",
    "implemented",
    "refactored",
    "rewrote",
    "built",
    "compiled",
    "deployed",
    "migrated",
    "documented",
    "affected",
    "new",
    "failing",
    "broken",
];

/// Words that join a clause to the one before: after one of these a verb of
/// the answer's own is a new clause, and the reading verb's reach ends there
/// ("I reviewed the code and tested it thoroughly"). A noun after it ("the
/// docs and all the files") continues the same clause.
const CLAUSE_JOINERS: &[&str] = &[
    "and", "but", "then", "so", "also", "while", "after", "before", "because", "since", "when",
];

/// Words that start a noun after a joiner, so that the clause goes on.
const NOUN_STARTS: &[&str] = &[
    "the",
    "a",
    "an",
    "its",
    "their",
    "all",
    "every",
    "each",
    "both",
    "any",
    "other",
    "these",
    "those",
    "some",
    "related",
    "relevant",
    "remaining",
    "same",
    "of",
];

/// Words that make a passive: "every file was reviewed".
const PASSIVE_AUX: &[&str] = &["was", "were", "been", "is", "are", "got", "being"];

/// Words that end the reach of "thoroughly" or "in depth" over a reading verb:
/// it is said of something else ("the change is thoroughly tested", "a defense
/// in depth approach").
const DEPTH_BREAKS: &[&str] = &[
    "is", "are", "was", "were", "be", "been", "which", "that", "follows", "uses", "approach",
    "defense", "defence",
];

/// What "thoroughly" says of a thing that is not a reading.
const DEPTH_OF_OTHERS: &[&str] = &[
    "tested",
    "covered",
    "documented",
    "validated",
    "checked",
    "verified",
];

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

/// What a word that names a file ("policy.rs", "capabilities/io/src/lib.rs",
/// "`Makefile`") is made into by [`tokens`]: one noun, whatever the name holds.
const FILE_TOKEN: &str = "\u{1}file";

/// Words that say who did what the answer reports: with one before it, a "to"
/// before a reading verb is no advice.
const FIRST_PERSON: &[&str] = &["i", "ive", "we", "weve", "im"];

/// Words right before "to" that make what follows an intent, a duty or a plan:
/// "I'm going to read", "we need to read", "I'd have to read".
const INTENT_BEFORE_TO: &[&str] = &[
    "need", "needs", "have", "has", "had", "want", "wants", "going", "plan", "plans", "like",
    "try", "tries", "intend", "hope", "ought", "about",
];

/// Words anywhere before "to" that make the sentence a conditional or a
/// plan: "I'd read it to confirm", "I should read policy.rs to confirm".
const ADVICE_BEFORE_MODALS: &[&str] = &[
    "id", "should", "will", "can", "could", "would", "must", "might", "may", "shall",
];

/// Words that make a reading verb after them advice or a plan, not a report:
/// "you should read", "to read", "I will read", "please read".
const ADVICE_BEFORE: &[&str] = &[
    "to", "should", "will", "can", "could", "would", "must", "might", "may", "shall", "wont",
    "you", "please", "lets", "gonna",
];

/// Words that may stand between [`ADVICE_BEFORE`] and its verb: "you should
/// also read", "I will then read", "should have read".
const ADVICE_SKIPS: &[&str] = &[
    "also",
    "then",
    "now",
    "just",
    "again",
    "next",
    "really",
    "simply",
    "carefully",
    "have",
    "always",
    "definitely",
    "first",
];

/// Words that open a sentence's lead-in before a comma and an imperative:
/// "Next, read", "Then, read", alongside "To confirm, read".
const LEAD_INS: &[&str] = &[
    "next",
    "then",
    "now",
    "finally",
    "also",
    "afterwards",
    "later",
];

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
pub(super) fn discloses_part(text: &str) -> bool {
    let lower = text
        .to_lowercase()
        .replace(['*', '_'], "")
        .replace(['\u{2019}', '\''], "");
    PART_DISCLOSURES.iter().any(|phrase| lower.contains(phrase))
}

/// A sentence of an answer that claims more than the reads cover.
pub(super) struct Claim<'a> {
    /// What the answer says, as the feedback quotes it.
    pub(super) what: &'static str,
    /// The files it is held to: the partial reads it is about.
    pub(super) held: Vec<&'a ReadSpan>,
    /// The sentence that says it, as written.
    pub(super) sentence: String,
}

/// The feedback for the first sentence of `answer` that claims more than the
/// reads in `spans` cover, or `None`.
pub(super) fn r13_feedback(answer: &str, spans: &[ReadSpan]) -> Option<String> {
    claim(answer, spans, discloses_part(answer)).map(|claim| feedback(claim.what, &claim.held))
}

/// Whether `answer` still claims more than the reads in `spans` cover: what
/// the coverage footer is put under it for.
pub(super) fn r13_stands(answer: &str, spans: &[ReadSpan]) -> bool {
    claim(answer, spans, discloses_part(answer)).is_some()
}

/// The first sentence of `text` that claims more than the reads in `spans`
/// cover, with the partial reads it is held to. When the text `disclosed`
/// which files were read in part ([`discloses_part`]), a claim that names no
/// file is not held.
pub(super) fn claim<'a>(text: &str, spans: &'a [ReadSpan], disclosed: bool) -> Option<Claim<'a>> {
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

/// Whether the words say something of the part that was read, not that all
/// was: a noun for files and a reading said of it in a relative clause
/// ("the code I *did* read line-by-line is sound", "the files we read in full
/// hold no `unsafe`").
fn restricts_to_what_was_read(tokens: &[String]) -> bool {
    tokens.iter().enumerate().any(|(at, _)| {
        if !is_generic_noun(tokens, at) {
            return false;
        }
        let mut next = at + 1;
        if !tokens
            .get(next)
            .is_some_and(|word| matches!(word.as_str(), "i" | "we"))
        {
            return false;
        }
        next += 1;
        if tokens
            .get(next)
            .is_some_and(|word| matches!(word.as_str(), "did" | "have" | "had" | "actually"))
        {
            next += 1;
        }
        next < tokens.len() && is_reading(tokens, next)
    })
}

/// The words of lowercase `text` as the structural checks read them: runs of
/// letters, digits, `'` and `-`, the `'` dropped, so that "security-relevant"
/// and "1-100" are one word each. A word that names a file (a name with a `.`,
/// `/` or `_` in it, or in backticks) is one [`FILE_TOKEN`], whatever it holds
/// (`run_state.rs` is not the word "run"), so that it is one noun of a clause
/// and one step of a verb's reach, however long its path.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn tokens(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for piece in text.split_whitespace() {
        if names_a_file(piece) {
            found.push(FILE_TOKEN.to_string());
            continue;
        }
        found.extend(
            piece
                .split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '-'))
                .map(|word| word.replace('\'', "").trim_matches('-').to_string())
                .filter(|word| !word.is_empty()),
        );
    }
    found
}

/// Whether the whitespace-separated `piece` names a file: a `.`, `/` or `_`
/// inside letters, or backticks around anything but a verb of reading.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn names_a_file(piece: &str) -> bool {
    let core = piece.trim_matches(|c: char| !c.is_alphanumeric());
    if piece.contains('`') {
        return !(READ_VERBS.contains(&core) || NOT_READING.contains(&core));
    }
    core.contains(['.', '/', '_']) && core.chars().any(char::is_alphabetic)
}

/// Whether the sentence is advice or a plan about reading, not a report of
/// it: a lead-in and an imperative after the comma ("To confirm, read
/// policy.rs in full."). A reading verb that follows "to", a modal, "you" or
/// "please" is [`is_advice`].
fn advises_reading(lower: &str) -> bool {
    let Some((lead, rest)) = lower.split_once(',') else {
        return false;
    };
    let lead = words(lead);
    let lead_in = lead.first().is_some_and(|word| word == "to")
        || (lead.len() == 1 && LEAD_INS.contains(&lead[0].as_str()));
    let verb = rest
        .split_whitespace()
        .find(|word| !matches!(*word, "please" | "also" | "then" | "now"));
    lead_in && verb.is_some_and(|word| matches!(word, "read" | "re-read" | "reread"))
}

/// Whether the verb at `at` is said as advice or a plan: "you should read",
/// "to read", "I will also read", "please read". A "to" is advice only when
/// no first person came earlier in the sentence: "I made sure to read" and "I
/// went back to read" say what was done, "To confirm, read" does not.
fn is_advice(tokens: &[String], at: usize) -> bool {
    let mut before = at;
    while before > 0 && ADVICE_SKIPS.contains(&tokens[before - 1].as_str()) {
        before -= 1;
    }
    if before == 0 {
        return false;
    }
    let word = tokens[before - 1].as_str();
    if word == "to" {
        let earlier = &tokens[..before - 1];
        let said = |list: &[&str]| earlier.iter().any(|word| list.contains(&word.as_str()));
        // "I'm going to read", "I'd have to read", "I'd read ... to confirm":
        // an intent, a duty or a plan. Else "to" is advice only when no first
        // person said it ("I made sure to read" reports).
        return earlier
            .last()
            .is_some_and(|prev| INTENT_BEFORE_TO.contains(&prev.as_str()))
            || said(ADVICE_BEFORE_MODALS)
            || !said(FIRST_PERSON);
    }
    ADVICE_BEFORE.contains(&word)
}

/// Whether the word at `at` is a verb of reading, said of something done.
/// "Went" and "walked" are one only in "went through": "the refactor went
/// smoothly" reads nothing. Nor is one that is advice ([`is_advice`]).
fn is_reading(tokens: &[String], at: usize) -> bool {
    let word = tokens[at].as_str();
    if is_review_of(tokens, at) {
        return true;
    }
    if !READ_VERBS.contains(&word) || is_advice(tokens, at) {
        return false;
    }
    !matches!(word, "went" | "walked") || tokens.get(at + 1).is_some_and(|next| next == "through")
}

/// Whether the word at `at` is the noun "review" said of what was done, with
/// what was reviewed after it: "line-by-line review of every
/// security-relevant surface", the claim session 1ead766d's report made. A
/// review asked for or advised ("you may want a review of all files") is
/// not one.
fn is_review_of(tokens: &[String], at: usize) -> bool {
    matches!(tokens[at].as_str(), "review" | "reviews")
        && tokens.get(at + 1).is_some_and(|next| next == "of")
        && !tokens[..at].iter().any(|word| {
            ADVICE_BEFORE.contains(&word.as_str())
                || matches!(
                    word.as_str(),
                    "want" | "need" | "needs" | "recommend" | "suggest" | "request" | "asked"
                )
        })
}

/// Whether the word at `at` is a noun for files, or names one.
fn is_file_noun(tokens: &[String], at: usize) -> bool {
    tokens.get(at).is_some_and(|word| word == FILE_TOKEN) || is_generic_noun(tokens, at)
}

/// Whether the word at `at` is a noun for files in general ("files", "code"),
/// not the name of one.
fn is_generic_noun(tokens: &[String], at: usize) -> bool {
    tokens.get(at).is_some_and(|word| {
        QUANTIFIED_NOUNS.contains(&word.as_str()) || FILE_NOUNS.contains(&word.as_str())
    })
}

/// Whether the word at `at` ends the reach of the verb of reading before it:
/// another verb ("applied", "explained"), a word that starts a clause about
/// something else ("is", "which", "that"), or a joiner ("and", "then") that is
/// followed by anything but a noun or another reading ("and tested it").
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn ends_clause(tokens: &[String], at: usize) -> bool {
    let word = tokens[at].as_str();
    if NOT_READING.contains(&word) {
        // "the changed files" is an adjective; "tested policy.rs" is a verb.
        return !is_generic_noun(tokens, at + 1);
    }
    if DEPTH_BREAKS.contains(&word) {
        return true;
    }
    if CLAUSE_JOINERS.contains(&word) {
        return match tokens.get(at + 1) {
            None => false,
            Some(next) => {
                !(NOUN_STARTS.contains(&next.as_str())
                    || is_file_noun(tokens, at + 1)
                    || is_reading(tokens, at + 1)
                    || next.starts_with(|c: char| c.is_ascii_digit()))
            }
        };
    }
    false
}

/// Whether the phrase at `tokens[start..end]` belongs to a clause of reading:
/// it holds a verb of reading itself ("fully read"), or one comes within
/// `reach` words before it with nothing in between that ends the clause
/// ([`ends_clause`]), or the phrase is the subject of a passive of reading
/// ("every file was reviewed"). `adverb`: a verb of reading right after it
/// counts too ("I thoroughly reviewed the files").
fn in_reading_clause(
    tokens: &[String],
    start: usize,
    end: usize,
    reach: usize,
    adverb: bool,
) -> bool {
    if (start..end).any(|at| is_reading(tokens, at)) {
        return true;
    }
    if let Some(verb) = (start.saturating_sub(reach)..start)
        .rev()
        .find(|&at| is_reading(tokens, at))
    {
        if !(verb + 1..start).any(|at| ends_clause(tokens, at)) {
            return true;
        }
    }
    if adverb {
        let ahead = tokens.len().min(end + 3);
        if let Some(verb) = (end..ahead).find(|&at| is_reading(tokens, at)) {
            if !(end..verb).any(|at| CLAUSE_JOINERS.contains(&tokens[at].as_str())) {
                return true;
            }
        }
    }
    let passive = tokens
        .get(end)
        .is_some_and(|word| PASSIVE_AUX.contains(&word.as_str()));
    passive && (end + 1..tokens.len().min(end + 3)).any(|at| is_reading(tokens, at))
}

/// Whether `phrase` (one of [`WHOLE_PHRASES`] or [`EVERY_FILE_PHRASES`]) is in
/// the words, in a clause of reading, and not narrowed to files this check
/// does not know ("every file changed").
fn claims_phrase(tokens: &[String], phrase: &str, reach: usize, narrows: bool) -> bool {
    let wanted = self::tokens(phrase);
    if wanted.is_empty() || tokens.len() < wanted.len() {
        return false;
    }
    (0..=tokens.len() - wanted.len()).any(|start| {
        let end = start + wanted.len();
        tokens[start..end] == wanted[..]
            && in_reading_clause(tokens, start, end, reach, false)
            && !(narrows
                && tokens[end..]
                    .iter()
                    .take(3)
                    .any(|word| NARROWING.contains(&word.as_str())))
    })
}

/// Whether the words say that `all`, `every` or `each` of some files was
/// read, with words in between ("I read all of the security-relevant files").
/// The quantifier and its noun are a clause of reading, the noun is within
/// [`QUANTIFIER_REACH`] words, and nothing narrows it to files this check does
/// not know, before the noun or after it ("all the affected files", "all the
/// test files pass").
fn quantifies_files(tokens: &[String]) -> bool {
    tokens.iter().enumerate().any(|(at, word)| {
        if !QUANTIFIERS.contains(&word.as_str()) {
            return false;
        }
        let after = &tokens[at + 1..];
        let Some(noun) = after
            .iter()
            .take(QUANTIFIER_REACH)
            .position(|word| QUANTIFIED_NOUNS.contains(&word.as_str()))
        else {
            return false;
        };
        let narrowed = |word: &String| {
            NARROWING.contains(&word.as_str())
                || NOT_READING.contains(&word.as_str())
                || NOT_ABOUT_READING.contains(&word.as_str())
        };
        in_reading_clause(tokens, at, at + noun + 2, VERB_REACH, false)
            && !after[..noun].iter().any(narrowed)
            && !after[noun + 1..].iter().take(3).any(narrowed)
    })
}

/// Whether the words claim a thing was read in depth or thoroughly: the
/// phrase belongs to a clause of reading ([`in_reading_clause`]), as its
/// adverb or after its object, and is not said of something else ("a defense
/// in depth approach", "the change is thoroughly tested").
fn claims_depth(tokens: &[String]) -> bool {
    (0..tokens.len()).any(|at| {
        let width = match tokens[at].as_str() {
            "thoroughly" | "in-depth" => 1,
            "in" if tokens.get(at + 1).is_some_and(|next| next == "depth") => 2,
            _ => return false,
        };
        // Said of the files, not of what was done to them: "thoroughly" next to
        // a reading is the claim, "thoroughly tested" is not.
        !tokens
            .get(at + width)
            .is_some_and(|next| DEPTH_OF_OTHERS.contains(&next.as_str()))
            && in_reading_clause(tokens, at, at + width, PHRASE_REACH, true)
    })
}

/// Whether the words say which lines were read: a verb of reading, then
/// `line` or `lines` and a number, with nothing in between that ends the
/// clause ("read lines 270-340", "read Cargo.toml in full, lines 1-100 and
/// 214-263"). A line cited for another reason ("the bug is at line 88") is no
/// disclosure.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn names_lines(tokens: &[String]) -> bool {
    tokens.windows(2).enumerate().any(|(at, pair)| {
        matches!(pair[0].as_str(), "line" | "lines")
            && pair[1].starts_with(|c: char| c.is_ascii_digit())
            && (at.saturating_sub(PHRASE_REACH)..at)
                .rev()
                .find(|&before| is_reading(tokens, before))
                .is_some_and(|verb| !(verb + 1..at).any(|between| ends_clause(tokens, between)))
    })
}

/// What [`fact`] says of each of the first [`MAX_LISTED`] of `held`, and how
/// many more.
pub(super) fn facts(held: &[&ReadSpan]) -> Vec<String> {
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
pub(super) fn fact(span: &ReadSpan) -> String {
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
pub(super) fn sentences(text: &str) -> Vec<(String, bool)> {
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
            assert!(said.contains("Say plainly in your answer"), "{said}");
        }
        // The footer stands under the same claim.
        assert!(r13_stands(
            "I've now read all the security-relevant files in depth.",
            &reads
        ));
        assert!(!r13_stands("It is fine.", &reads));
    }

    /// Session 1ead766d: the one bounce that sent the model to read thousands
    /// of lines cost half the session's input. With many lines unread, the
    /// feedback leads with saying so.
    #[test]
    fn with_many_lines_unread_the_feedback_leads_with_saying_so() {
        let said = r13_feedback(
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
        let said = r13_feedback("I read Cargo.toml in full.", &reads()).expect("a claim");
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
            let said = r13_feedback(text, &reads).unwrap_or_else(|| panic!("a claim: {text}"));
            assert!(said.contains("you looked at every file"), "{said}");
        }
        for text in [
            "You may want a review of every file before merging.",
            "I recommend a review of all the files.",
            "A review of the diff found nothing.",
            "**Method:** Pattern scans across all 1080 `.rs` files, plus **line-by-line review of ~17 security-relevant files — and even those only in part**.",
        ] {
            assert_eq!(r13_feedback(text, &reads), None, "{text}");
        }
        let answer = "**Files I read only partially** (and cited from): `bash.rs` (never read 701–1008), `sandbox.rs` (never read 761–1161).\n\n\
                      The security-critical code I *did* read line-by-line is genuinely well-defended, and my core verdict stands. \
                      But I won't claim I reviewed every file — I didn't.";
        assert!(discloses_part(answer));
        assert_eq!(r13_feedback(answer, &reads), None);
        // A sentence about the part read is no claim of the whole, even with
        // nothing disclosed.
        assert_eq!(
            r13_feedback(
                "The security-critical code I *did* read line-by-line is sound.",
                &reads
            ),
            None
        );
        // A disclosure does not excuse a claim about a file it names.
        let named = "I read policy.rs in full. The rest I read only in part.";
        assert!(r13_feedback(named, &reads).is_some_and(|said| said.contains("policy.rs")));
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
            assert_eq!(r13_feedback(answer, &reads), None, "{answer}");
            assert!(!r13_stands(answer, &reads), "{answer}");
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
            assert!(r13_feedback(answer, &reads).is_some(), "{answer}");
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
            let said = r13_feedback(answer, &reads)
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
            assert_eq!(r13_feedback(answer, &reads), None, "{answer}");
            assert!(!r13_stands(answer, &reads), "{answer}");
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

    /// A line cited for another reason does not turn the claim off.
    #[test]
    fn a_line_cited_for_another_reason_is_no_disclosure() {
        let reads = reads();
        for answer in [
            "I read every file in full and the bug is at line 88 of Cargo.toml.",
            "I read all the files in depth; line 12 of Cargo.toml has the bug.",
        ] {
            assert!(r13_feedback(answer, &reads).is_some(), "{answer}");
        }
    }

    #[test]
    fn a_sentence_that_names_its_lines_is_a_disclosure() {
        let reads = reads();
        assert!(r13_feedback("I read Cargo.toml in full.", &reads).is_some());
        for answer in [
            "I read lines 1-100 and 214-263 of Cargo.toml in full.",
            "I read Cargo.toml in full, lines 1-100 and 214-263.",
            "I read line 5 of Cargo.toml in full.",
        ] {
            assert_eq!(r13_feedback(answer, &reads), None, "{answer}");
        }
    }
}
