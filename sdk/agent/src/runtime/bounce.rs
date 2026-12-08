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
//! by answering the note, or that comes straight after it (no tool call
//! between) and keeps under [`SHORT_SHARE_PERCENT`] of a substantial answer,
//! is sent back once more, once a run, from the finish retries. When it
//! cannot be sent back (that once is spent, or the retries are), it is
//! accepted, with a line in lulu's words under it ([`LEFT_OUT_NOTE`]) when
//! it is shorter than the answer it replaces. The longer answer is not put
//! back: a check found a problem in it, the user would get it unchecked, and
//! every frontend already shows it as a rejected draft.

use model::Message;

use super::capability_set::FinishVeto;

/// An answer sent back is substantial from this many characters: a shorter
/// one has little to lose, and a rewrite may well be shorter.
pub(super) const SUBSTANTIAL_CHARS: usize = 600;

/// A rewrite that comes straight after the note and keeps less than this
/// share of a substantial answer (in percent of its characters) left the
/// answer out. A fix takes a wrong line out, not most of the answer.
pub(super) const SHORT_SHARE_PERCENT: usize = 40;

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

/// The line under an accepted rewrite that is shorter than the answer it
/// replaces and could not be sent back again.
pub(super) const LEFT_OUT_NOTE: &str = "Note from lulu: this answer replaces a longer one \
     that a check sent back (shown as a rejected draft), and may leave part of it out.";

impl FinishVeto {
    /// The message the model is sent for this veto: [`note`]. Every
    /// sent-back answer, whatever check sent it, goes to the model through
    /// this.
    pub(super) fn message(&self) -> Message {
        Message::user(note(&self.feedback))
    }
}

/// What the model reads when a check sends its answer back: `feedback`, the
/// check's own words, in lulu's frame.
pub(super) fn note(feedback: &str) -> String {
    format!(
        "Note from lulu (the program running you), not from the user. A check sent your \
         answer above back before the user saw it:\n\n{feedback}\n\nThe user has not seen \
         that answer and will see only your next one, in its place. Make any tool calls you \
         need, then write the complete answer again with this fixed: everything it should \
         say, not only the fix. Do not reply to this note."
    )
}

/// Why a rewrite is not the whole answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Shortfall {
    /// It came straight after the note and is `rewrite` characters long,
    /// where the answer sent back was `draft`.
    Short { rewrite: usize, draft: usize },
    /// It opens with `opener`, a reply to the note.
    RepliesToNote { opener: String },
}

impl Shortfall {
    /// What the model is told, inside [`note`], when its rewrite goes back.
    pub(super) fn feedback(&self) -> String {
        match self {
            Self::Short { rewrite, draft } => format!(
                "Your answer above is {rewrite} characters long, and the answer it replaces \
                 was {draft}: it leaves most of that answer out. The user never saw that \
                 answer, so what it said is lost unless you write it again."
            ),
            Self::RepliesToNote { opener } => format!(
                "Your answer above opens with \"{opener}\", a reply to lulu's note, but the \
                 user never saw the note or the answer it was about."
            ),
        }
    }
}

/// The answer a check sent back this run, as far as its rewrite is judged
/// against it.
#[derive(Debug, Clone, Copy)]
struct Draft {
    /// Its length in characters, trimmed.
    chars: usize,
    /// It opened with one of [`OPENERS`] itself: the words answer the user
    /// (who may have said "that's wrong"), not the note.
    opened_so: bool,
}

/// What the run remembers of the answers checks sent back, to judge the
/// rewrite ([`Self::judge`]).
#[derive(Debug, Default)]
pub(super) struct SentBack {
    /// The longest answer a check sent back this run: a rewrite that was
    /// itself sent back does not lower the bar.
    draft: Option<Draft>,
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
        if self.draft.is_none_or(|draft| chars > draft.chars) {
            self.draft = Some(Draft {
                chars,
                opened_so: opener(answer).is_some(),
            });
        }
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
        let draft = self.draft?;
        if !draft.opened_so {
            if let Some(opener) = opener(rewrite) {
                return Some(Shortfall::RepliesToNote { opener });
            }
        }
        let chars = rewrite.trim().chars().count();
        let short = !self.moved_on
            && draft.chars >= SUBSTANTIAL_CHARS
            && chars * 100 < draft.chars * SHORT_SHARE_PERCENT;
        short.then_some(Shortfall::Short {
            rewrite: chars,
            draft: draft.chars,
        })
    }

    /// Whether `rewrite` is shorter than the answer a check sent back: what
    /// [`LEFT_OUT_NOTE`] says of an accepted rewrite that [`Self::judge`]
    /// found short of the answer.
    pub(super) fn shorter(&self, rewrite: &str) -> bool {
        self.draft
            .is_some_and(|draft| rewrite.trim().chars().count() < draft.chars)
    }
}

/// The reply-to-the-note words `text` opens with, as written, past
/// whitespace and the marks of a heading, emphasis or a quote.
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
