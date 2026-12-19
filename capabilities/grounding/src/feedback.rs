//! What the grounding hooks say: the bounce, and the words of the rules
//! that read the ledger's checks and searches.

use capabilities_core::{history::shown_command, OutputVerdict};

use crate::claims::{claimed_counts, claims_zero, speaks_of_search};
use crate::ledger::{CountedSearch, Observation, SearchedBy};
use crate::shell_search::names_pattern;

/// The verdict on an answer with `problems`: accepted with none, sent back
/// with the one, or with all of them numbered in one message. Session
/// 1ead766d was sent back once for each problem, each time with the whole
/// context again; one message lets the model fix them in one revision.
pub(super) fn one_bounce(problems: Vec<String>) -> OutputVerdict {
    match problems.len() {
        0 => OutputVerdict::Accept,
        1 => OutputVerdict::Retry(problems.into_iter().next().unwrap_or_default()),
        count => {
            let listed: Vec<String> = problems
                .iter()
                .enumerate()
                .map(|(at, problem)| format!("{}. {problem}", at + 1))
                .collect();
            OutputVerdict::Retry(format!(
                "Your answer has {count} problems. Fix all of them in one revision:\n\n{}",
                listed.join("\n\n")
            ))
        }
    }
}

/// The unverified-change rule: an answer that `claims` it works, held to the
/// checks of the turn. One problem at most: the changed-after-failure check,
/// else the unrun-change check, else the outstanding-failure check, the first
/// that applies. `failure` is the outstanding failed check and whether the code
/// changed after it; `unchecked`, whether the code changed and nothing ran
/// since.
pub(super) fn unverified_change_feedback(
    claims: bool,
    discloses: bool,
    unchecked: bool,
    failure: Option<&(Observation, bool)>,
) -> Option<String> {
    if !claims {
        return None;
    }
    // The changed-after-failure check — a check failed, no check of its kind
    // has passed since, and the code changed after it. No other command can
    // pass a failed check (`echo ok`, `python3 main.py`, a passing `cargo
    // build` for a failed `cargo test`): only that kind of check, run again.
    // The unrun-change check would take such a command for a run, and the
    // outstanding-failure check stands down because the code changed, so this
    // comes first. An answer that says it did not verify makes no claim to
    // check.
    if let Some((failed, true)) = failure {
        if !discloses {
            let command = shown_command(failed.target.as_deref().unwrap_or("the build/test"));
            return Some(format!(
                "You said it works, but `{command}` failed and has not been run since your \
                 last change. Run it again and say what the result was, or say in your \
                 answer that you did not verify it."
            ));
        }
    }
    // The unrun-change check — the code was changed this turn and nothing ran
    // after the last change (a command that ran before it checked the code as
    // it was), yet the answer says it works. Any command that completed and
    // gathered nothing is a run, whatever it is (`python3 benchmark.py`, not
    // only a known test runner). Gated on an actual change, not any tool work,
    // so read-only / docs / config turns aren't pestered for a run. An answer
    // that says it did not verify makes the claim the unrun-change check is
    // asking for.
    if unchecked && !discloses {
        return Some(
            "You said it works, but nothing was run after your last change. Run it \
             (the test, the build or the program) and say what the result was, or say \
             in your answer that you did not verify it."
                .to_string(),
        );
    }
    // The outstanding-failure check — a check failed, no check of its kind has
    // passed since, and the code has not changed since: a failure of code that
    // was changed after it says nothing about the code now (the
    // changed-after-failure check and the unrun-change check are the gates that
    // apply then).
    if let Some((failed, false)) = failure {
        let diag = failed
            .diagnostic
            .as_deref()
            .unwrap_or("(no diagnostic captured)");
        let command = shown_command(failed.target.as_deref().unwrap_or("the build/test"));
        let code = failed
            .exit
            .map_or_else(|| "non-zero".to_string(), |status| status.to_string());
        return Some(format!(
            "You said it works, but `{command}` failed with exit {code} and no check of its \
             kind has passed since. Fix the code, run it again and say what the result \
             was. Do not change the test to make it pass.\n\nDiagnostic:\n{diag}"
        ));
    }
    None
}

/// The contradicted-count rule over the lowercase answer `lower`: for each
/// pattern of `searches`, the first sentence whose count the searches for it
/// contradict, or whose zero rests on a cut output. Each problem names what
/// searched.
pub(super) fn contradicted_count_feedback(lower: &str, searches: &[CountedSearch]) -> Vec<String> {
    let mut patterns: Vec<&str> = searches
        .iter()
        .map(|search| search.pattern.as_str())
        .collect();
    patterns.sort_unstable();
    patterns.dedup();
    patterns
        .into_iter()
        .filter_map(|pattern| {
            let found: Vec<&CountedSearch> = searches
                .iter()
                .filter(|search| search.pattern == pattern)
                .collect();
            count_problem(lower, pattern, &found)
        })
        .collect()
}

/// The problem with the first sentence of `lower` whose count for `pattern`
/// the `found` searches for it contradict, or whose zero rests on a cut output.
fn count_problem(lower: &str, pattern: &str, found: &[&CountedSearch]) -> Option<String> {
    // A pattern only a shell line searched for is a string typed into
    // a command (`grep -rn test src`), often a common word: a
    // sentence is held to it only when it names the pattern.
    let shell_only = found
        .iter()
        .all(|search| matches!(search.by, SearchedBy::Shell(_)));
    let in_capitals = found.iter().any(|search| search.in_capitals);
    // A pattern in capitals (`TODO`) is named by its plural too ("TODOs").
    let plural = format!("{pattern}s");
    let supports = |n: usize| {
        found.iter().any(|search| {
            n == search.hits.count || (!search.hits.complete && n > search.hits.count)
        })
    };
    for sentence in lower.split(['.', '\n', ';']) {
        if !sentence.contains(pattern) {
            continue;
        }
        if shell_only
            && !names_pattern(sentence, pattern)
            && !(in_capitals && names_pattern(sentence, &plural))
        {
            continue;
        }
        // "5 plugins installed" after a `grep plugins` is a count of
        // plugins, not of what the search printed.
        if !speaks_of_search(sentence, pattern, in_capitals) {
            continue;
        }
        let zero_contradicted =
            claims_zero(sentence) && found.iter().any(|search| search.hits.count > 0);
        // A zero from a line that cut its output says nothing of the
        // matches it cut, unless the sentence says it was cut.
        let zero_unproven = claims_zero(sentence)
            && found.iter().all(|search| search.hits.cut_output)
            && !discloses_cut(sentence);
        let wrong_count = claimed_counts(sentence, pattern, in_capitals)
            .into_iter()
            .find(|n| !supports(*n));
        if zero_unproven && !zero_contradicted && wrong_count.is_none() {
            return Some(format!(
                "Your answer claims zero/none for `{pattern}`, but {} printed only part of \
                 its matches (`| head`, or a cut output), so what it shows says nothing of \
                 the rest. Search again without the cut, or say the result was only the \
                 first matches.",
                joined(found.iter().map(|search| searcher(search)))
            ));
        }
        if zero_contradicted || wrong_count.is_some() {
            let claim = wrong_count.map_or_else(|| "zero/none".to_string(), |n| n.to_string());
            return Some(format!(
                "Your answer claims {claim} for `{pattern}`, but {} this turn. Report the \
                 count the search found, or say what your number counts if it is not that \
                 search's matches.",
                joined(found.iter().map(|search| found_by(search)))
            ));
        }
    }
    None
}

/// `parts` joined with " and ", the same part once.
fn joined(parts: impl Iterator<Item = String>) -> String {
    let mut seen: Vec<String> = Vec::new();
    for part in parts {
        if !seen.contains(&part) {
            seen.push(part);
        }
    }
    seen.join(" and ")
}

/// What ran `search`, as the bounce names it: its command, or the tool.
fn searcher(search: &CountedSearch) -> String {
    match &search.by {
        SearchedBy::Tool(tool) => format!("a `{}` for it", tool.as_str()),
        SearchedBy::Shell(command) => format!("`{}`", shown_command(command)),
    }
}

/// What `search` found: "`grep -c TODO src` found 3 hit(s)", or "at least"
/// for a count that is only a floor.
fn found_by(search: &CountedSearch) -> String {
    let hits = search.hits;
    let floor = if hits.complete { "" } else { "at least " };
    format!("{} found {floor}{} hit(s)", searcher(search), hits.count)
}

/// Whether `sentence` (lowercase) says what it counted was only part of the
/// matches: it names the cut, a limit or a floor.
pub(super) fn discloses_cut(sentence: &str) -> bool {
    [
        "head", "first", "shown", "visible", "truncat", "limit", "capped", "at least", "not all",
        "partial", "cut",
    ]
    .iter()
    .any(|word| sentence.contains(word))
}

/// The files read this turn and unchanged since, for the end of the request,
/// each with the lines read when that was not all of it
/// ([`ReadCandidate::listed`]); `None` with nothing to list.
pub(super) fn render_reads(reads: &[String]) -> Option<String> {
    if reads.is_empty() {
        return None;
    }
    Some(format!(
        "Files you read this turn, unchanged since: {}",
        reads.join(", ")
    ))
}
