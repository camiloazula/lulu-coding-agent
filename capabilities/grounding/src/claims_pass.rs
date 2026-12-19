//! The claims pass: one reading of the answer and of the prose the turn
//! wrote ([`super::prose`]) against the tool calls on record.
//!
//! - The partial-read rule in prose: a file that says every file was read, or a
//!   file read in full, when the reads cover part of it
//!   ([`super::rules::partial_read`]).
//! - The contradicted-count rule's cut: none, or only in tests, for a name a
//!   search looked for and cut short with `| head` ([`super::cut_claims`]).
//! - The unshown-citation rule: a citation of lines the tools never showed, or
//!   of a file that is not there ([`super::citations`], [`super::shown`]).
//! - The unshown-citation rule's quote check: a call the sentence quotes that
//!   is not on the lines it cites, and code called non-test that is test code,
//!   or the other way.
//!
//! Each problem has a key, so it is put to the model once a turn; what is
//! left is said under the answer ([`footer`]). It reads files (the prose,
//! the cited files) and may walk the workspace once: the caller runs it off
//! the async worker.

use std::fmt::Write as _;
use std::path::PathBuf;

use super::citations::{
    calls, citations, claims_non_test, is_test_line, named_lines, quote_windows, quoted_calls,
    Citation, Resolved, Resolver,
};
use super::claims::{claims_zero, speaks_of_search};
use super::cut_claims::claims_only_in_tests;
use super::feedback::discloses_cut;
use super::ledger::reads::ReadSpan;
use super::prose::{added_lines, current, Before};
use super::read_claims::sentences;
use super::rules::partial_read::{claim, discloses_part, facts};
use super::shell_search::names_pattern;
use super::shown::Shown;

/// How much of a sentence or a line a message quotes.
const QUOTED_CHARS: usize = 160;

/// A prose file the turn wrote, and what it held before.
#[derive(Clone, Debug)]
pub(super) struct ProseFile {
    /// The path as the model spelled it.
    pub(super) shown: String,
    pub(super) normalized: String,
    pub(super) before: Before,
}

/// What the pass reads, taken from the ledger and the session.
#[derive(Clone, Debug, Default)]
pub(super) struct PassInput {
    pub(super) answer: String,
    pub(super) prose: Vec<ProseFile>,
    pub(super) spans: Vec<ReadSpan>,
    pub(super) shown: Shown,
    /// The names each search the turn cut with `| head` looked for.
    pub(super) cut: Vec<Vec<String>>,
    /// The patterns the count rule holds the answer to (lowercase).
    pub(super) counted: Vec<String>,
    /// Of those, the ones written in capitals (`TODO`).
    pub(super) counted_in_capitals: Vec<String>,
    /// The patterns a search printed all the matches of (lowercase).
    pub(super) complete: Vec<String>,
    pub(super) roots: Vec<PathBuf>,
}

/// What kind of problem an [`Issue`] is: each kind goes back as one
/// message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
    Coverage,
    Cut,
    Citation,
    Quote,
}

/// One problem the pass found.
#[derive(Clone, Debug)]
pub(super) struct Issue {
    /// What it is put to the model once a turn by.
    pub(super) key: String,
    pub(super) kind: Kind,
    /// What the model is told.
    pub(super) feedback: String,
    /// One line for the footer under the answer.
    pub(super) short: String,
    /// Whether it goes back to the model, or is only said in the footer: a
    /// citation of a file no tool showed this session may rest on a call
    /// before a resume whose output the journal does not keep.
    pub(super) bounces: bool,
}

/// Where a sentence is: the answer, or a line of a prose file.
#[derive(Clone, Debug)]
enum Place {
    Answer,
    File { shown: String, line: usize },
}

impl Place {
    fn said(&self) -> String {
        match self {
            Self::Answer => "Your answer".to_string(),
            Self::File { shown, line } => format!("`{shown}` (line {line}, which you wrote)"),
        }
    }

    fn key(&self) -> String {
        match self {
            Self::Answer => "answer".to_string(),
            Self::File { shown, line } => format!("{shown}:{line}"),
        }
    }

    fn short(&self) -> String {
        match self {
            Self::Answer => "the answer".to_string(),
            Self::File { shown, line } => format!("{shown} line {line}"),
        }
    }
}

/// Every problem of the answer and of the prose of `input`.
pub(super) fn run(input: &PassInput) -> Vec<Issue> {
    let mut issues = Vec::new();
    let mut resolver = Resolver::new(&input.shown, &input.roots);
    let mut sentences_at: Vec<(Place, String)> = sentences(&input.answer)
        .into_iter()
        .map(|(sentence, _)| (Place::Answer, sentence))
        .collect();
    for file in &input.prose {
        let before = match &file.before {
            Before::Absent => "",
            Before::Text(text) => text.as_str(),
            Before::Unknown => continue,
        };
        let Some(after) = current(std::path::Path::new(&file.normalized)) else {
            continue;
        };
        let added = added_lines(before, &after);
        coverage_in_prose(&mut issues, input, file, &added, discloses_part(&after));
        for (line, text) in added {
            for (sentence, _) in sentences(&text) {
                sentences_at.push((
                    Place::File {
                        shown: file.shown.clone(),
                        line,
                    },
                    sentence,
                ));
            }
        }
    }
    for (place, sentence) in &sentences_at {
        cut_claim(&mut issues, input, place, sentence);
        let cited = citations(sentence);
        if cited.is_empty() {
            continue;
        }
        let resolved: Vec<Resolved> = cited
            .iter()
            .map(|citation| resolver.resolve(&citation.path))
            .collect();
        for (citation, resolved) in cited.iter().zip(&resolved) {
            citation_issue(&mut issues, &resolver, input, place, citation, resolved);
        }
        let at = CitedSentence {
            place,
            sentence,
            cited: &cited,
            resolved: &resolved,
        };
        quote_issue(&mut issues, &mut resolver, input, &at);
    }
    issues
}

/// The partial-read rule over the lines a prose file gained: the first claim of
/// the whole in them, held to the partial reads.
fn coverage_in_prose(
    issues: &mut Vec<Issue>,
    input: &PassInput,
    file: &ProseFile,
    added: &[(usize, String)],
    disclosed: bool,
) {
    for (line, text) in added {
        let Some(found) = claim(text, &input.spans, disclosed) else {
            continue;
        };
        let which = if found.held.len() == 1 {
            "a file"
        } else {
            "these files"
        };
        let quoted = clip(&found.sentence);
        issues.push(Issue {
            key: format!("coverage:{}", file.shown),
            kind: Kind::Coverage,
            feedback: format!(
                "`{}` (line {line}, which you wrote) says {}: \"{quoted}\". The reads on record \
                 show only part of {which}: {}. Edit that line to say which files you read only \
                 in part, or read the lines it rests on with `read`.",
                file.shown,
                found.what,
                facts(&found.held).join("; ")
            ),
            short: format!(
                "{} line {line} says {} (\"{quoted}\")",
                file.shown, found.what
            ),
            bounces: true,
        });
        return;
    }
}

/// The contradicted-count rule's cut: the sentence says none, or only in tests,
/// of a name that only a cut search looked for.
fn cut_claim(issues: &mut Vec<Issue>, input: &PassInput, place: &Place, sentence: &str) {
    if input.cut.is_empty() {
        return;
    }
    let lower = sentence.to_lowercase();
    let zero = claims_zero(&lower);
    let only_tests = claims_only_in_tests(&lower);
    if !(zero || only_tests) || discloses_cut(&lower) {
        return;
    }
    if input
        .complete
        .iter()
        .any(|pattern| names_pattern(&lower, pattern))
    {
        return;
    }
    let named = input.cut.iter().flatten().find(|name| {
        names_pattern(&lower, name)
            // A zero the count rule holds is its own.
            && !(zero
                && !only_tests
                && input.counted.contains(name)
                && speaks_of_search(&lower, name, input.counted_in_capitals.contains(name)))
    });
    let Some(name) = named else {
        return;
    };
    let claim = if only_tests {
        "is found only in tests"
    } else {
        "is found nowhere"
    };
    let quoted = clip(sentence.trim());
    issues.push(Issue {
        key: format!("cut:{}:{name}", place.key()),
        kind: Kind::Cut,
        feedback: format!(
            "{} says `{name}` {claim}: \"{quoted}\". But the search that looked for it this \
             turn stopped at its `| head`, so the matches past the cut were never shown: the \
             one that matters may be among them. Search again without the cut (`text_search`, \
             or the line without `| head`), or say the search showed only its first matches.",
            place.said()
        ),
        short: format!(
            "{}: `{name}` {claim}, from a search cut by `| head`",
            place.short()
        ),
        bounces: true,
    });
}

/// The unshown-citation rule: the citation's lines were shown, and its file is
/// there.
fn citation_issue(
    issues: &mut Vec<Issue>,
    resolver: &Resolver<'_>,
    input: &PassInput,
    place: &Place,
    citation: &Citation,
    resolved: &Resolved,
) {
    let mut bounces = true;
    let problem = match resolved {
        Resolved::Shown(candidates) => {
            let covered = candidates.iter().any(|candidate| {
                citation
                    .ranges
                    .iter()
                    .all(|&(from, to)| input.shown.covers(candidate, from, to))
            });
            // A call before the session was resumed may have shown them: the
            // journal keeps no output of a search or a shell line.
            if covered
                || candidates
                    .iter()
                    .any(|candidate| input.shown.may_have_shown_before(candidate))
            {
                return;
            }
            let lines: Vec<String> = candidates
                .iter()
                .map(|candidate| {
                    let file = resolver.relative(candidate);
                    match input.shown.ranges_text(candidate) {
                        Some(ranges) => format!("{ranges} of `{file}`"),
                        None => format!("all of `{file}`"),
                    }
                })
                .collect();
            format!("the tools showed you only {}", lines.join(", and "))
        }
        Resolved::Unshown(found) => {
            bounces = false;
            let files: Vec<String> = found
                .iter()
                .take(3)
                .map(|file| format!("`{}`", resolver.relative(file)))
                .collect();
            format!("no tool call on record showed {}", files.join(" or "))
        }
        Resolved::Missing(nearest) => match nearest {
            Some(nearest) => format!(
                "no file `{}` is in the workspace; did you mean `{nearest}`?",
                citation.path
            ),
            None => format!("no file `{}` is in the workspace", citation.path),
        },
        Resolved::Unknown => return,
    };
    issues.push(Issue {
        key: format!("citation:{}:{}", place.key(), citation.text),
        kind: Kind::Citation,
        feedback: format!(
            "`{}` ({}): {problem}{}",
            citation.text,
            place.short(),
            if problem.ends_with('?') { "" } else { "." }
        ),
        short: format!("`{}` ({}): {problem}", citation.text, place.short()),
        bounces,
    });
}

/// One sentence of the answer or of the prose, with what it cites: where it
/// is, its text, its citations, and the file each citation resolved to.
#[derive(Clone, Copy)]
struct CitedSentence<'a> {
    place: &'a Place,
    sentence: &'a str,
    cited: &'a [Citation],
    resolved: &'a [Resolved],
}

/// The unshown-citation rule's quote check: a call the sentence quotes is on
/// none of the lines it cites, or what it calls non-test (or only tests) is the
/// other.
fn quote_issue(
    issues: &mut Vec<Issue>,
    resolver: &mut Resolver<'_>,
    input: &PassInput,
    at: &CitedSentence<'_>,
) {
    let CitedSentence {
        place,
        sentence,
        cited,
        resolved,
    } = *at;
    // One file, and it is known which: a citation of two files, or of a name
    // two files share, says too little of where a quote is.
    let files: Vec<&String> = resolved
        .iter()
        .filter_map(|resolved| match resolved {
            Resolved::Shown(files) | Resolved::Unshown(files) if files.len() == 1 => files.first(),
            _ => None,
        })
        .collect();
    if files.len() != resolved.len() || files.windows(2).any(|pair| pair[0] != pair[1]) {
        return;
    }
    let Some(&file) = files.first() else {
        return;
    };
    // A file the model wrote or edited this session is not the file the
    // sentence may describe: "removed the `clone()` at `lib.rs:88`" is true
    // of the file before the edit.
    if input.shown.was_written(file) {
        return;
    }
    let relative = resolver.relative(file);
    let Some(lines) = resolver.lines(file) else {
        return;
    };
    let lower = sentence.to_lowercase();
    let mut ranges: Vec<(usize, usize)> = cited
        .iter()
        .flat_map(|citation| citation.ranges.clone())
        .collect();
    if ranges.iter().any(|&(_, to)| to > lines.len()) {
        return;
    }
    let first = cited.first().map_or("", |citation| citation.text.as_str());
    if claims_non_test(&lower) && !claims_only_in_tests(&lower) {
        if let Some(&(line, _)) = ranges
            .iter()
            .find(|&&(from, _)| is_test_line(&relative, lines, from))
        {
            issues.push(Issue {
                key: format!("test:{}:{first}", place.key()),
                kind: Kind::Quote,
                feedback: format!(
                    "{} calls what `{first}` cites non-test code, but line {line} of it is test \
                     code (a test file, or after its `#[cfg(test)]`). Cite non-test lines, or say \
                     it is in tests.",
                    place.said()
                ),
                short: format!(
                    "`{first}` ({}) is test code, called non-test",
                    place.short()
                ),
                bounces: true,
            });
            return;
        }
    }
    ranges.extend(named_lines(&lower));
    let windows = quote_windows(&ranges, lines.len());
    let quoted = quoted_calls(sentence);
    if windows.is_empty() || quoted.is_empty() {
        return;
    }
    let on_lines = |name: &str| {
        windows
            .iter()
            .any(|&(from, to)| lines[from - 1..to].iter().any(|line| calls(line, name)))
    };
    if quoted.iter().any(|(_, name)| on_lines(name)) {
        return;
    }
    let (span, _) = &quoted[0];
    let (from, _) = ranges[0];
    let held = clip(lines[from - 1].trim());
    issues.push(Issue {
        key: format!("quote:{}:{first}", place.key()),
        kind: Kind::Quote,
        feedback: format!(
            "{} quotes `{span}` at `{first}`, but no call of it is on those lines: line {from} is \
             `{held}`. Cite the line the call is on, or quote what the line holds.",
            place.said()
        ),
        short: format!(
            "`{first}` ({}) does not hold `{span}`; line {from} is `{held}`",
            place.short()
        ),
        bounces: true,
    });
}

/// `text`, cut to [`QUOTED_CHARS`] with `…` when longer.
fn clip(text: &str) -> String {
    if text.chars().count() <= QUOTED_CHARS {
        return text.to_string();
    }
    let cut: String = text.chars().take(QUOTED_CHARS).collect();
    format!("{cut}…")
}

/// The problems of `issues` as one message for each kind: the citations
/// together, each other problem on its own.
pub(super) fn feedback(issues: &[&Issue]) -> Vec<String> {
    let mut problems: Vec<String> = issues
        .iter()
        .filter(|issue| issue.kind != Kind::Citation)
        .map(|issue| issue.feedback.clone())
        .collect();
    let cited: Vec<&str> = issues
        .iter()
        .filter(|issue| issue.kind == Kind::Citation)
        .map(|issue| issue.feedback.as_str())
        .collect();
    if !cited.is_empty() {
        let listed: Vec<String> = cited
            .iter()
            .take(MAX_CITATIONS)
            .map(|line| format!("- {line}"))
            .collect();
        let more = cited.len().saturating_sub(MAX_CITATIONS);
        let more = if more > 0 {
            format!("\n- and {more} more")
        } else {
            String::new()
        };
        problems.push(format!(
            "These citations point at lines the tools did not show you this session, or at no \
             file:\n{}{more}\nCite only lines you were shown: read them with `read` and cite what \
             you read, or drop the line numbers. In a file you wrote, fix it with `edit`.",
            listed.join("\n")
        ));
    }
    problems
}

/// How many citations one message lists.
const MAX_CITATIONS: usize = 10;

/// The note under an answer that still stands on what the tools did not
/// show: the counts of what was read and cut, the files read in part, and
/// the problems left. `None` when nothing is left.
pub(super) fn footer(
    spans: &[ReadSpan],
    cut_searches: usize,
    claim_stands: bool,
    issues: &[Issue],
) -> Option<String> {
    if !claim_stands && issues.is_empty() {
        return None;
    }
    let whole = spans.iter().filter(|span| span.coverage.is_whole()).count();
    let partial: Vec<&ReadSpan> = spans
        .iter()
        .filter(|span| !span.coverage.is_whole())
        .collect();
    let files = if whole == 1 { "file" } else { "files" };
    let mut text = format!(
        "Note from lulu (its record of the tool calls): Read in full: {whole} {files}; in part: \
         {}; searches cut by head: {cut_searches}.",
        partial.len()
    );
    if !partial.is_empty() {
        text.push_str("\nRead only in part:");
        for fact in facts(&partial) {
            let _ = write!(text, "\n- {fact}");
        }
    }
    if !issues.is_empty() {
        text.push_str("\nNot backed by what the tools showed:");
        for issue in issues.iter().take(MAX_CITATIONS) {
            let _ = write!(text, "\n- {}", issue.short);
        }
        if issues.len() > MAX_CITATIONS {
            let _ = write!(text, "\n- and {} more", issues.len() - MAX_CITATIONS);
        }
    }
    Some(text)
}
