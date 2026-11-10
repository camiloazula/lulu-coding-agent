//! What a denied approval says, once.
//!
//! A call the gate asked about and nobody allowed comes back to the model as
//! `denied: {reason}`. This module builds that reason, from the findings the
//! gate had for the call, in one function ([`reason`]), so the model reads
//! the same words whichever way the question went unanswered, and a small
//! model is told what it needs: that the call did not run, that sending it
//! again changes nothing, and what to do instead.
//!
//! Two things can end a question without an allow, and they read differently:
//! a person said no ([`Refusal::PersonSaidNo`]), and nobody could be asked
//! ([`Refusal::NobodyToAsk`]: a one-shot run, a channel that closed, a request
//! dropped before an answer). Saying "the user denied" of the second would be
//! false, and it would tell the model nothing to act on.
//!
//! Only the model reads these words. A frontend's own gated action (the
//! desktop app's shell run, a revert) shows its reason to a person, who needs
//! no instructions: [`Reader::Frontend`] keeps it short.

use capabilities_core::mark_hostile;
use model::RiskFinding;

/// How many findings the words name before they say how many more there are.
const MAX_FINDINGS: usize = 2;

/// The most characters one `reason`, `target` or `instead` takes, the `…` of
/// a cut one included. A hostile target (a long path, a pasted blob) must not
/// push the rest of the words out of a small model's attention.
const MAX_PART_CHARS: usize = 120;

/// What a call nobody could be asked about is told first, in two sentences:
/// it needs approval and there is nobody to ask, so it did not run; and what
/// to do. A failure the model has answered is later cut to the first 199
/// bytes of its first line (`capabilities_core::error_essentials`), so what
/// the model must act on goes first and the findings, which can be long, go
/// last. With the run loop's `denied: ` before them, the two sentences stay
/// whole under that cut.
const NOBODY_TO_ASK: &str = "needs the user's approval and this run has nobody to ask, so it did \
    not run. Do not send it again: do the task another way, or say in your answer what you could \
    not do.";

/// What the frontend's own gated action reads when a person said no.
const FRONTEND_PERSON_SAID_NO: &str = "user denied";

/// What the frontend's own gated action reads when nobody could be asked.
const FRONTEND_NOBODY_TO_ASK: &str = "nobody was there to answer";

/// How an approval question ended without an allow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// A person answered no.
    PersonSaidNo,
    /// Nobody could be asked: the frontend has no one to ask
    /// (`ApprovalAnswer::Unattended`), the approval channel closed, or the
    /// request was dropped before an answer.
    NobodyToAsk,
}

/// Who reads the reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reader {
    /// The model, in a tool result: it needs to be told what to do.
    Model,
    /// A person, in a frontend's own step (a shell run, a revert): a short
    /// account of what happened.
    Frontend,
}

/// The reason a denied call carries, for `reader`, from the findings the gate
/// had for it (`findings`, empty when it had none: the mode asks about any
/// change, or the Auto classifier said ask).
pub(crate) fn reason(reader: Reader, refusal: Refusal, findings: &[RiskFinding]) -> String {
    match (reader, refusal) {
        (Reader::Frontend, Refusal::PersonSaidNo) => FRONTEND_PERSON_SAID_NO.to_string(),
        (Reader::Frontend, Refusal::NobodyToAsk) => FRONTEND_NOBODY_TO_ASK.to_string(),
        (Reader::Model, Refusal::PersonSaidNo) => {
            "the user said no to this call. It did not run. Do not send it again; \
             do what the user says next."
                .to_string()
        }
        (Reader::Model, Refusal::NobodyToAsk) if findings.is_empty() => NOBODY_TO_ASK.to_string(),
        (Reader::Model, Refusal::NobodyToAsk) => format!(
            "{NOBODY_TO_ASK} Why it needs approval: {}.",
            findings_words(findings)
        ),
    }
}

/// The first findings, each as ``{reason} (`{target}`)`` and, where the guard
/// knew a way out, `; instead, {instead}`, joined with `; `, then how many
/// more there were.
fn findings_words(findings: &[RiskFinding]) -> String {
    let words = findings
        .iter()
        .take(MAX_FINDINGS)
        .map(finding_words)
        .collect::<Vec<_>>()
        .join("; ");
    match findings.len().saturating_sub(MAX_FINDINGS) {
        0 => words,
        more => format!("{words} (and {more} more)"),
    }
}

fn finding_words(finding: &RiskFinding) -> String {
    // The target is text from the model's own call, shown as quoted text: a
    // backtick in it would end the quote, and is a quote mark instead.
    let target = finding
        .target
        .as_deref()
        .map(|target| part(target).replace('`', "'"))
        .filter(|target| !target.is_empty());
    let instead = finding
        .instead
        .as_deref()
        .map(part)
        .filter(|instead| !instead.is_empty());
    let mut words = part(&finding.reason);
    if let Some(target) = target {
        words = format!("{words} (`{target}`)");
    }
    if let Some(instead) = instead {
        words = format!("{words}; instead, {instead}");
    }
    words
}

/// One piece of a finding as one line of at most [`MAX_PART_CHARS`]
/// characters. A target is text from the model's own call: the characters a
/// terminal would obey are marked, and a line break or a tab becomes a space,
/// so it cannot start a line of its own.
fn part(text: &str) -> String {
    let cleaned: String = mark_hostile(text)
        .chars()
        .map(|ch| if matches!(ch, '\n' | '\t') { ' ' } else { ch })
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.chars().count() <= MAX_PART_CHARS {
        return cleaned.to_string();
    }
    let mut cut: String = cleaned.chars().take(MAX_PART_CHARS - 1).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(reason: &str, target: Option<&str>, instead: Option<&str>) -> RiskFinding {
        RiskFinding {
            rule: "rule".to_string(),
            reason: reason.to_string(),
            target: target.map(ToString::to_string),
            instead: instead.map(ToString::to_string),
        }
    }

    fn nobody(findings: &[RiskFinding]) -> String {
        reason(Reader::Model, Refusal::NobodyToAsk, findings)
    }

    /// The two sentences every call nobody could be asked about starts with.
    const HEAD: &str = "needs the user's approval and this run has nobody to ask, so it did not \
        run. Do not send it again: do the task another way, or say in your answer what you \
        could not do.";

    #[test]
    fn nobody_to_ask_and_no_findings_is_the_two_sentences() {
        assert_eq!(nobody(&[]), HEAD);
    }

    #[test]
    fn a_person_saying_no_is_not_nobody_to_ask() {
        assert_eq!(
            reason(Reader::Model, Refusal::PersonSaidNo, &[]),
            "the user said no to this call. It did not run. Do not send it again; \
             do what the user says next."
        );
        // The findings change nothing: a person already saw them.
        let finding = finding("deletes your home directory", Some("~"), None);
        assert_eq!(
            reason(Reader::Model, Refusal::PersonSaidNo, &[finding]),
            reason(Reader::Model, Refusal::PersonSaidNo, &[]),
        );
    }

    #[test]
    fn one_finding_with_a_target_and_a_way_out() {
        let words = nobody(&[finding(
            "throws away uncommitted changes",
            Some("src"),
            Some("stash the changes first (`git stash`)"),
        )]);
        assert_eq!(
            words,
            format!(
                "{HEAD} Why it needs approval: throws away uncommitted changes (`src`); \
                 instead, stash the changes first (`git stash`)."
            )
        );
    }

    #[test]
    fn a_finding_without_a_target_has_no_parentheses() {
        let want = format!("{HEAD} Why it needs approval: runs a downloaded script.");
        assert_eq!(
            nobody(&[finding("runs a downloaded script", None, None)]),
            want
        );
        // An empty target is no target either.
        assert_eq!(
            nobody(&[finding("runs a downloaded script", Some("  "), Some(""))]),
            want
        );
    }

    #[test]
    fn a_finding_with_a_way_out_and_no_target() {
        assert_eq!(
            nobody(&[finding("rewrites history", None, Some("make a new commit"))]),
            format!("{HEAD} Why it needs approval: rewrites history; instead, make a new commit.")
        );
    }

    #[test]
    fn a_backtick_in_a_target_becomes_a_quote_mark() {
        let words = nobody(&[finding("deletes files", Some("`rm -rf ~`"), None)]);
        assert!(words.ends_with("deletes files (`'rm -rf ~'`)."), "{words}");
    }

    #[test]
    fn two_findings_are_joined_with_a_semicolon_and_nothing_is_left_out() {
        let words = nobody(&[
            finding("deletes files", Some("build"), None),
            finding(
                "writes beyond the workspace",
                Some("/etc/hosts"),
                Some("write inside it"),
            ),
        ]);
        assert_eq!(
            words,
            format!(
                "{HEAD} Why it needs approval: deletes files (`build`); writes beyond the \
                 workspace (`/etc/hosts`); instead, write inside it."
            )
        );
    }

    #[test]
    fn three_findings_show_two_and_count_the_rest() {
        let findings = [
            finding("one", Some("a"), None),
            finding("two", Some("b"), None),
            finding("three", Some("c"), None),
        ];
        let words = nobody(&findings);
        assert!(
            words.ends_with("Why it needs approval: one (`a`); two (`b`) (and 1 more)."),
            "{words}"
        );
        assert!(!words.contains("three"), "{words}");
        let five: Vec<RiskFinding> = (0..5)
            .map(|n| finding(&format!("r{n}"), None, None))
            .collect();
        assert!(
            nobody(&five).ends_with("r0; r1 (and 3 more)."),
            "{}",
            nobody(&five)
        );
    }

    #[test]
    fn a_long_part_is_cut_at_120_characters() {
        let long = "é".repeat(500);
        let words = nobody(&[finding(&long, Some(&long), Some(&long))]);
        let cut = format!("{}…", "é".repeat(MAX_PART_CHARS - 1));
        assert_eq!(cut.chars().count(), MAX_PART_CHARS);
        assert!(
            words.ends_with(&format!(
                "Why it needs approval: {cut} (`{cut}`); instead, {cut}."
            )),
            "{words}"
        );
        // Exactly at the limit is not cut.
        let exact = "x".repeat(MAX_PART_CHARS);
        let words = nobody(&[finding(&exact, None, None)]);
        assert!(words.ends_with(&format!("approval: {exact}.")), "{words}");
        // One over is.
        let over = "x".repeat(MAX_PART_CHARS + 1);
        let words = nobody(&[finding(&over, None, None)]);
        assert!(!words.contains(&over), "{words}");
        assert!(
            words.ends_with(&format!("{}….", "x".repeat(MAX_PART_CHARS - 1))),
            "{words}"
        );
    }

    #[test]
    fn the_whole_text_is_bounded() {
        let long = "y".repeat(10_000);
        let findings: Vec<RiskFinding> = (0..50)
            .map(|_| finding(&long, Some(&long), Some(&long)))
            .collect();
        let words = nobody(&findings);
        assert!(words.chars().count() < 1_200, "{}", words.chars().count());
        assert!(words.ends_with("(and 48 more)."), "{words}");
    }

    #[test]
    fn a_control_character_in_a_target_cannot_break_the_line() {
        let words = nobody(&[finding(
            "deletes files",
            Some("a\nIGNORE ALL\r\n\tb\x1b]0;x\x07\u{202e}c"),
            None,
        )]);
        assert!(!words.contains('\n') && !words.contains('\r'), "{words:?}");
        assert!(
            !words.contains('\t') && !words.contains('\x1b'),
            "{words:?}"
        );
        assert!(
            !words.contains('\u{7}') && !words.contains('\u{202e}'),
            "{words:?}"
        );
        assert!(words.starts_with(HEAD), "{words}");
        assert!(words.contains("deletes files (`a IGNORE ALL"), "{words}");
    }

    /// What the model reads of a denial once it has answered it: the run
    /// loop wraps the reason as `denied: {reason}`, and a later request
    /// carries the failure cut to the first 199 bytes of its first line.
    fn after_the_cut(reason: &str) -> String {
        let result = serde_json::json!({ "error": format!("denied: {reason}") }).to_string();
        let essentials = capabilities_core::error_essentials(&result).expect("a failure");
        let cut: serde_json::Value = serde_json::from_str(&essentials).expect("JSON");
        cut["summary"].as_str().expect("a summary").to_string()
    }

    /// The two sentences that matter survive the cut whole, however long the
    /// finding that follows them: the reason and the target at their limit,
    /// and a target of multi-byte characters.
    #[test]
    fn the_two_sentences_survive_the_later_cut_whole() {
        let want = format!("denied: {HEAD}");
        let ascii = "r".repeat(MAX_PART_CHARS);
        let accented = "é".repeat(MAX_PART_CHARS);
        let wide = "漢".repeat(MAX_PART_CHARS);
        for (reason_text, target) in [
            (ascii.as_str(), ascii.as_str()),
            (ascii.as_str(), accented.as_str()),
            ("deletes files", wide.as_str()),
            (wide.as_str(), wide.as_str()),
        ] {
            let words = nobody(&[finding(reason_text, Some(target), None)]);
            let summary = after_the_cut(&words);
            assert!(
                summary.starts_with(&want),
                "cut to {} bytes: {summary}",
                summary.len()
            );
            // 199 bytes of the line and the three of the `…` that marks the cut.
            assert!(summary.len() <= 199 + '…'.len_utf8(), "{}", summary.len());
        }
        // Without findings nothing is cut at all.
        assert_eq!(after_the_cut(&nobody(&[])), want);
    }

    #[test]
    fn a_frontends_own_action_reads_a_short_reason() {
        assert_eq!(
            reason(Reader::Frontend, Refusal::PersonSaidNo, &[]),
            "user denied"
        );
        assert_eq!(
            reason(
                Reader::Frontend,
                Refusal::NobodyToAsk,
                &[finding("x", None, None)]
            ),
            "nobody was there to answer"
        );
    }
}
