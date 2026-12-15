//! What the model is told when a final answer is sent back, and what its
//! rewrite is held to.
//!
//! A check that sends an answer back (a capability's `before_finish`, or the
//! run's own rewrite check below) has its words put to the model as a user
//! message, the only kind a chat template has for them. A weak model reads
//! that message as the user correcting it and answers the correction ("You're
//! right — I cited the wrong line …"), and that short reply became the
//! answer while the findings it replaced were lost (session 1ead766d, turn
//! 6). So every sent-back answer's feedback goes to the model in one frame,
//! [`note`]: it is lulu's note, not the user's words, the user has not seen
//! the answer, and the next answer replaces it whole. The answer it is about
//! stays in the history as the assistant message just before the note.
//!
//! A weak model does not always heed the note, so a free-text rewrite is
//! judged against the answer sent back ([`SentBack::judge`]): one that opens
//! by answering the note and keeps under [`REPLY_SHARE_PERCENT`] of that
//! answer, or that comes straight after it (no tool call between) and keeps
//! under [`SHORT_SHARE_PERCENT`] of a substantial answer, is sent back once
//! more, once a run. That bounce is the run's own and takes none of the
//! finish retries, so the checks judge every answer they judged before. Some
//! checks ask for a shorter answer ("say it is not there; do not describe
//! it"), so a short rewrite is told to send itself again as it is when what
//! it left out is what the check asked to take out; sent again, it stands,
//! with nothing under it. A rewrite that still answers the note when it can
//! no longer be sent back is accepted with a line in lulu's words under it
//! ([`LEFT_OUT_NOTE`]). The longer answer is not put back: a check found a
//! problem in it, the user would get it unchecked, and every frontend
//! already shows it as a rejected draft.

use crate::run::hooks::FinishVeto;
use crate::run::run_history::RunHistory;

/// An answer sent back is substantial from this many characters: a shorter
/// one has little to lose, and a rewrite may well be shorter.
pub(super) const SUBSTANTIAL_CHARS: usize = 600;

/// A rewrite that comes straight after the note and keeps less than this
/// share of a substantial answer (in percent of its characters) left the
/// answer out. A fix takes a wrong line out, not most of the answer.
pub(super) const SHORT_SHARE_PERCENT: usize = 40;

/// A rewrite that opens by answering the note and keeps at least this share
/// of the answer sent back (in percent of its characters) is taken for the
/// whole answer with an unlucky first line, and stands.
pub(super) const REPLY_SHARE_PERCENT: usize = 60;

/// What a rewrite that answers the note opens with, lowercase, with a plain
/// apostrophe: the words a model uses to the person who corrected it. Kept
/// tight, since a false alarm costs the turn a pass.
const OPENERS: [&str; 9] = [
    "you're right",
    "you are right",
    "you're absolutely right",
    "you are absolutely right",
    "you're correct",
    "you are correct",
    "good catch",
    "i cited the wrong",
    "corrected statement",
];

/// The line under an accepted rewrite that still answers the note, and is
/// short of the answer it replaces, when it could not be sent back again.
pub(in crate::run) const LEFT_OUT_NOTE: &str = "Note from lulu: this answer replaces a longer one \
     that a check sent back (shown as a rejected draft), and may leave part of it out.";

/// How the answer sent back is given again: as text, or as a call of the
/// structured run's finish tool.
#[derive(Debug, Clone, Copy)]
pub(in crate::run) enum BounceForm<'a> {
    Text,
    Call(&'a str),
}

/// The kind of the label on a sent-back answer's note.
pub(in crate::run) const SENT_BACK_KIND: &str = "answer_sent_back";

impl FinishVeto {
    /// Send the model this veto's note ([`note`]) as lulu's own, under its
    /// label. Every sent-back answer, whatever check sent it, goes to the
    /// model through this.
    pub(in crate::run) fn send_back(&self, history: &mut RunHistory, rewrite: BounceForm<'_>) {
        history.push_notice(SENT_BACK_KIND, &note(&self.feedback, rewrite));
    }
}

/// What the model reads when a check sends its answer back: `feedback`, the
/// check's own words, in lulu's frame. A structured answer is a call, and a
/// call carries all of it: a check that says "continue" (an output cut at the
/// length limit) is answered by a whole call, not a second part.
pub(in crate::run) fn note(feedback: &str, rewrite: BounceForm<'_>) -> String {
    let again = match rewrite {
        BounceForm::Text => "write the complete answer again with this fixed: everything it \
                          should say, not only the fix"
            .to_string(),
        BounceForm::Call(tool) => format!(
            "call `{tool}` again with the whole answer, with this fixed: one call carries all \
             of it, not a continuation and not only the fix"
        ),
    };
    format!(
        "Note from lulu (the program running you), not from the user. A check sent your \
         answer above back before the user saw it:\n\n{feedback}\n\nThe user has not seen \
         that answer and will see only your next one, in its place. Make any tool calls you \
         need, then {again}. Do not reply to this note."
    )
}

/// Why a rewrite is not the whole answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::run) enum Shortfall {
    /// It came straight after the note and is `rewrite` characters long,
    /// where the answer sent back was `draft`.
    Short { rewrite: usize, draft: usize },
    /// It opens with `opener`, a reply to the note.
    RepliesToNote { opener: String },
}

impl Shortfall {
    /// What the model is told, inside [`note`], when its rewrite goes back.
    pub(in crate::run) fn feedback(&self) -> String {
        match self {
            Self::Short { rewrite, draft } => format!(
                "Your answer above is {rewrite} characters long, and the answer it replaces \
                 was {draft}: it leaves most of that answer out, and the user never saw that \
                 answer. If what you left out is what the check asked you to take out, send \
                 your answer above again as it is. Otherwise write the rest of it again."
            ),
            Self::RepliesToNote { opener } => format!(
                "Your answer above opens with \"{opener}\", a reply to lulu's note, but the \
                 user never saw the note or the answer it was about."
            ),
        }
    }
}

/// What the run remembers of the answers checks sent back, to judge the
/// rewrite ([`Self::judge`]).
#[derive(Debug, Default)]
pub(in crate::run) struct SentBack {
    /// The length in characters, trimmed, of the longest answer a check sent
    /// back since the model last made a tool call: a rewrite that was itself
    /// sent back does not lower the bar, and an answer after more work sets
    /// it anew. `None` until a check sends one back.
    bar: Option<usize>,
    /// The last answer sent back opened with one of [`OPENERS`] itself: the
    /// words answer the user (who may have said "that's wrong"), not the
    /// note.
    opened_so: bool,
    /// The model made a tool call since the last answer was sent back: its
    /// next answer comes after more work and may be shorter by right (an edit
    /// made, then a line that says so).
    moved_on: bool,
    /// A rewrite was sent back once already for leaving the answer out.
    asked_again: bool,
}

impl SentBack {
    /// A check sent back `answer`.
    pub(super) fn record(&mut self, answer: &str) {
        let chars = answer.trim().chars().count();
        if self.moved_on || self.bar.is_none_or(|bar| chars > bar) {
            self.bar = Some(chars);
        }
        self.opened_so = opener(answer).is_some();
        self.moved_on = false;
    }

    /// The model made a tool call.
    pub(super) fn moved_on(&mut self) {
        self.moved_on = true;
    }

    /// Whether a rewrite may still be sent back for leaving the answer out:
    /// once a run.
    pub(super) fn may_ask_again(&self) -> bool {
        !self.asked_again
    }

    /// A rewrite was sent back for leaving the answer out.
    pub(super) fn asked_again(&mut self) {
        self.asked_again = true;
    }

    /// Whether `rewrite`, a final answer given after a check sent one back,
    /// leaves that answer out. `None` when nothing was sent back.
    pub(super) fn judge(&self, rewrite: &str) -> Option<Shortfall> {
        let bar = self.bar?;
        let chars = rewrite.trim().chars().count();
        if !self.opened_so && chars * 100 < bar * REPLY_SHARE_PERCENT {
            if let Some(opener) = opener(rewrite) {
                return Some(Shortfall::RepliesToNote { opener });
            }
        }
        let short =
            !self.moved_on && bar >= SUBSTANTIAL_CHARS && chars * 100 < bar * SHORT_SHARE_PERCENT;
        short.then_some(Shortfall::Short {
            rewrite: chars,
            draft: bar,
        })
    }
}

/// The reply-to-the-note words `text` opens with, as written, past
/// whitespace and the marks of a heading, emphasis or a quote.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn opener(text: &str) -> Option<String> {
    let start =
        text.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '#' | '*' | '_' | '>'));
    OPENERS.iter().find_map(|words| {
        let len = prefix_len(start, words)?;
        let rest = &start[len..];
        let ends_word = rest.chars().next().is_none_or(|c| !c.is_alphanumeric());
        ends_word.then(|| start[..len].to_string())
    })
}

/// The length in bytes of the start of `text` that spells `words` (lowercase,
/// plain apostrophe), any case and either apostrophe; `None` when it does not
/// start so.
fn prefix_len(text: &str, words: &str) -> Option<usize> {
    let mut chars = text.char_indices();
    for want in words.chars() {
        let (_, got) = chars.next()?;
        let got = if got == '\u{2019}' { '\'' } else { got };
        if !got.to_lowercase().eq(std::iter::once(want)) {
            return None;
        }
    }
    Some(chars.next().map_or(text.len(), |(at, _)| at))
}

#[cfg(test)]
mod tests;
