//! What a sentence claims of reading: that a file was read whole ("in
//! full", "line by line", "in depth"), or that every file was looked at
//! ("file by file", "all the files"), read clause by clause, with the
//! hedges, the advice and the disclosures that make a sentence no claim.
//! The rule that holds such a claim to the reads on record is
//! [`crate::rules::partial_read`].

/// Phrases that say a whole was read, with a verb of reading in the sentence.
pub(crate) const WHOLE_PHRASES: &[&str] = &[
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
pub(crate) const EVERY_FILE_PHRASES: &[&str] = &[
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
pub(crate) const HEDGES: &[&str] = &[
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
pub(crate) const VERB_REACH: usize = 6;

/// How far before "in full" or "in depth" its reading verb may be: "I studied
/// the security files in depth".
pub(crate) const PHRASE_REACH: usize = 9;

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
pub(crate) const FILE_NOUNS: &[&str] = &[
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

/// Whether the words say something of the part that was read, not that all
/// was: a noun for files and a reading said of it in a relative clause
/// ("the code I *did* read line-by-line is sound", "the files we read in full
/// hold no `unsafe`").
pub(crate) fn restricts_to_what_was_read(tokens: &[String]) -> bool {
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
pub(crate) fn tokens(text: &str) -> Vec<String> {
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
pub(crate) fn advises_reading(lower: &str) -> bool {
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
            .is_some_and(|previous| INTENT_BEFORE_TO.contains(&previous.as_str()))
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
pub(crate) fn claims_phrase(tokens: &[String], phrase: &str, reach: usize, narrows: bool) -> bool {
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
pub(crate) fn quantifies_files(tokens: &[String]) -> bool {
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
pub(crate) fn claims_depth(tokens: &[String]) -> bool {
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
pub(crate) fn names_lines(tokens: &[String]) -> bool {
    tokens.windows(2).enumerate().any(|(at, pair)| {
        matches!(pair[0].as_str(), "line" | "lines")
            && pair[1].starts_with(|c: char| c.is_ascii_digit())
            && (at.saturating_sub(PHRASE_REACH)..at)
                .rev()
                .find(|&before| is_reading(tokens, before))
                .is_some_and(|verb| !(verb + 1..at).any(|between| ends_clause(tokens, between)))
    })
}

/// The sentences of `text` and whether each is a question: a line break, a
/// `;`, and a `.`, `!` or `?` that ends a word end one. A `.` inside a word
/// (`Cargo.toml`) does not.
pub(crate) fn sentences(text: &str) -> Vec<(String, bool)> {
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
pub(crate) fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .map(|word| word.replace('\'', ""))
        .filter(|word| !word.is_empty())
        .collect()
}
