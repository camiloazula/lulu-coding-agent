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
//! a person said no ([`ApprovalRefusal::PersonSaidNo`]), and nobody could be asked
//! ([`ApprovalRefusal::NobodyToAsk`]: a one-shot run, a channel that closed, a request
//! dropped before an answer). Saying "the user denied" of the second would be
//! false, and it would tell the model nothing to act on.
//!
//! Only the model reads these words. A frontend's own gated action (the
//! desktop app's shell run, a revert) shows its reason to a person, who needs
//! no instructions: [`Reader::Frontend`] keeps it short.

use capabilities_core::{mark_hostile, ToolIdentity};
use milo_guards::shell::Rule;
use model::RiskFinding;

/// How many findings the words name before they say how many more there are.
const MAX_FINDINGS: usize = 2;

/// The most characters one `reason`, `target` or `instead` takes, the `…` of
/// a cut one included. A hostile target (a long path, a pasted blob) must not
/// push the rest of the words out of a small model's attention.
const MAX_PART_CHARS: usize = 120;

/// What a call nobody could be asked about is told first, in two sentences:
/// it needs approval and there is nobody to ask, so it did not run; and what
/// to do. A failure the model has answered is later cut to the first 197
/// bytes of its first line (`capabilities_core::error_essentials`), so what
/// the model must act on goes first and the findings, which can be long, go
/// last. With the run loop's `denied: ` before them, the two sentences stay
/// whole under that cut.
const NOBODY_TO_ASK: &str = "needs the user's approval and this run has nobody to ask, so it did \
    not run. Do not send it again: do the task another way, or say in your answer what you could \
    not do.";

/// What a `bash` call that typed its code inline is told when nobody could be
/// asked: the same two facts, then the way through. Writing the code to a
/// file with `write` runs unasked (the guard reads no file it did not see
/// written on the same line), and a weak model that is only told "do it
/// another way" sends new inline code until its budget ends. The whole text
/// is at most 189 bytes so it survives the later cut to 197 bytes with
/// `denied: ` before it.
const NOBODY_TO_ASK_INLINE_CODE: &str = "needs the user's approval and this run has nobody to \
    ask, so it did not run. Do not send code inline: write it to a file with the write tool, then \
    run the file (`python3 solve.py`).";

/// How the shell guard words a finding for code an interpreter was given on
/// the line (`python3 -c`, `node -e`, `ruby -e`, `perl -e`, a here-document fed to `python3 -`) that
/// it could not read whole; `unknown` also covers other lines, so the
/// reason is what tells them apart. A test reads real lines through the guard
/// to keep this in step with it.
const INLINE_CODE_REASON: &str = "runs code the guard does not read";

/// What the frontend's own gated action reads when a person said no.
const FRONTEND_PERSON_SAID_NO: &str = "user denied";

/// What the frontend's own gated action reads when nobody could be asked.
const FRONTEND_NOBODY_TO_ASK: &str = "nobody was there to answer";

/// How an approval question ended without an allow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ApprovalRefusal {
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

/// Whether the call is a `bash` line asked about only because it runs code it
/// was given inline that the guard could not read whole: the one refusal a
/// script file gets around. A line with any other finding is not, since the
/// file would be asked about for that one too.
fn is_inline_code(tool_name: &str, findings: &[RiskFinding]) -> bool {
    matches!(ToolIdentity::parse(tool_name), Some(ToolIdentity::Bash))
        && !findings.is_empty()
        && findings.iter().all(|finding| {
            finding.rule == Rule::Unknown.name() && finding.reason.starts_with(INLINE_CODE_REASON)
        })
}

/// The reason a denied call carries, for `reader`, from the findings the gate
/// had for it (`findings`, empty when it had none: the mode asks about any
/// change, or the Auto classifier said ask) and the tool it was a call of.
pub(crate) fn reason(
    reader: Reader,
    refusal: ApprovalRefusal,
    tool_name: &str,
    findings: &[RiskFinding],
) -> String {
    match (reader, refusal) {
        (Reader::Frontend, ApprovalRefusal::PersonSaidNo) => FRONTEND_PERSON_SAID_NO.to_string(),
        (Reader::Frontend, ApprovalRefusal::NobodyToAsk) => FRONTEND_NOBODY_TO_ASK.to_string(),
        (Reader::Model, ApprovalRefusal::PersonSaidNo) => {
            "the user said no to this call. It did not run. Do not send it again; \
             do what the user says next."
                .to_string()
        }
        (Reader::Model, ApprovalRefusal::NobodyToAsk) if findings.is_empty() => {
            NOBODY_TO_ASK.to_string()
        }
        (Reader::Model, ApprovalRefusal::NobodyToAsk) => format!(
            "{} Why it needs approval: {}.",
            if is_inline_code(tool_name, findings) {
                NOBODY_TO_ASK_INLINE_CODE
            } else {
                NOBODY_TO_ASK
            },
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
mod tests;
