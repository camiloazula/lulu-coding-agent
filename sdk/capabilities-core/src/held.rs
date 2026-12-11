//! A call lulu held back: the run's own guards refused to run it, so it is no
//! failure of the tool and no denial of yours.
//!
//! The run marks the end of such a call with a [`Held`] (`agent::RunEvent::ToolEnd`,
//! `agent::AgentEvent::ToolEnd`), a typed marker the reducer reads
//! (`agent::turn`); nothing ever looks for it in the text. The model's own
//! result is the guard's text, written for the model
//! (`docs/design/weak-model-guards.md`); a person reads [`Held::notice`]
//! instead, which says what lulu did and why in words that need no knowledge
//! of the guard.
//!
//! Two places hold a call: the run loop's own guards, before the gates, and a
//! capability's gate that refuses with [`crate::ToolGate::hold`] (grounding's
//! read-before-edit, its test-file rule and its package check, and the guide
//! guard). Only a refusal of lulu's own is held. A permission gate's denial
//! (the user's policy or answer, the shell rules among them) stays a denial,
//! a call whose arguments cannot be read or decoded is a failure of the
//! model's, and a tool that ran and failed stays one. The redundant-result
//! guard holds nothing either: the call ran and its genuine result is what a
//! person sees, only the copy the model reads is replaced.

use std::borrow::Cow;

/// Which guard held a call back.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Held {
    /// A read or search that would return what the turn already has, after a
    /// run of calls that found nothing new.
    NoProgress,
    /// Reading and searching are off for now: a run of calls found nothing
    /// new, and the tools are no longer offered.
    GatheringStopped,
    /// The same call, with the same arguments, made again with nothing
    /// changed since.
    Repeated,
    /// An edit of a file whose last edits failed, with no read of it since.
    EditRetry,
    /// A change of a file the model has not read this turn (grounding's
    /// read-before-edit).
    ReadFirst,
    /// A change of a test file while a check it covers still fails
    /// (grounding's test-file rule).
    TestWhileFailing,
    /// An install of a package its registry does not have (grounding's
    /// package check).
    UnknownPackage,
    /// A change before the guide files that cover it were read
    /// (workspace-context's guide guard). Carries the guide or guides the
    /// model had not read, as the refusal names them ([`GuideFiles`]), for the
    /// person's notice.
    GuideFirst(GuideFiles),
    /// A read of the same log, file or status a third time while a job runs:
    /// the model is sent to `wait` instead.
    PollingJob,
}

/// The guide files a [`Held::GuideFirst`] waits for, as the refusal names them
/// (`AGENTS.md`, or `AGENTS.md and services/api/AGENTS.md`).
///
/// A [`Held`] is `Copy`, and every frontend passes it by value, so the text is
/// kept once for the process and the hold points at it. There are as many
/// texts as there are distinct sets of guides a project makes the model wait
/// for, which is a handful; past [`GuideFiles::MOST`] distinct texts, a new
/// one is kept as no file at all (the notice then names none), so a process
/// that is fed guide names without end holds a bounded few kilobytes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GuideFiles(&'static str);

impl std::fmt::Debug for GuideFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self.0, f)
    }
}

impl GuideFiles {
    /// The most distinct texts a process keeps.
    pub const MOST: usize = 256;
    /// The most bytes of one text.
    const LONGEST: usize = 400;

    /// No file named: the notice says "the project guide".
    #[must_use]
    pub const fn none() -> Self {
        Self("")
    }

    /// The hold for `files`, a text of at most 400 bytes (a longer one is cut
    /// at a character).
    #[must_use]
    pub fn new(files: &str) -> Self {
        Self(Self::table().keep(files, Self::MOST))
    }

    /// The hold for `files` when this process already keeps that text (a
    /// refusal it made), else none. Reading a recorded hold (a saved trace, a
    /// journal) uses this: what is read from disk takes no slot, so old
    /// records cannot fill the table.
    #[must_use]
    pub fn known(files: &str) -> Self {
        Self(Self::table().find(files))
    }

    fn table() -> &'static Kept {
        static KEPT: Kept = Kept::new();
        &KEPT
    }

    /// The files, as the refusal names them; empty when none is named.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

/// The texts [`GuideFiles`] points at, kept for the process.
struct Kept(std::sync::Mutex<Vec<&'static str>>);

impl Kept {
    const fn new() -> Self {
        Self(std::sync::Mutex::new(Vec::new()))
    }

    /// `files` as the text kept for it, the empty text when none is.
    fn find(&self, files: &str) -> &'static str {
        let kept = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.iter()
            .find(|known| **known == files)
            .copied()
            .unwrap_or("")
    }

    /// `files` (cut to [`GuideFiles::LONGEST`]) as a kept text; the empty text
    /// when it is empty, or when `most` other texts are kept already.
    fn keep(&self, files: &str, most: usize) -> &'static str {
        let mut end = files.len().min(GuideFiles::LONGEST);
        while !files.is_char_boundary(end) {
            end -= 1;
        }
        let files = &files[..end];
        if files.is_empty() {
            return "";
        }
        let mut kept = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(known) = kept.iter().find(|known| **known == files) {
            return known;
        }
        if kept.len() >= most {
            return "";
        }
        let leaked: &'static str = Box::leak(files.to_string().into_boxed_str());
        kept.push(leaked);
        leaked
    }
}

impl serde::Serialize for GuideFiles {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0)
    }
}

impl<'de> serde::Deserialize<'de> for GuideFiles {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let files = <String as serde::Deserialize>::deserialize(deserializer)?;
        Ok(Self::known(&files))
    }
}

impl Held {
    /// Every kind (a guide hold with no file named).
    pub const ALL: [Self; 9] = [
        Self::NoProgress,
        Self::GatheringStopped,
        Self::Repeated,
        Self::EditRetry,
        Self::ReadFirst,
        Self::TestWhileFailing,
        Self::UnknownPackage,
        Self::GuideFirst(GuideFiles::none()),
        Self::PollingJob,
    ];

    /// Whether this hold asks the model to read something before it makes the
    /// call again (the guide guard's and the read-before-edit gate's), so that
    /// two of them are one refusal that names every read.
    #[must_use]
    pub const fn asks_for_a_read(self) -> bool {
        matches!(self, Self::GuideFirst(_) | Self::ReadFirst)
    }

    /// Whether `other` is the same kind of hold, whatever it carries.
    #[must_use]
    pub fn same_kind(self, other: Self) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }

    /// What a person reads under the step: what lulu did and why, in one
    /// line.
    #[must_use]
    pub fn notice(self) -> Cow<'static, str> {
        if let Self::GuideFirst(files) = self {
            if !files.as_str().is_empty() {
                return Cow::Owned(format!(
                    "lulu held this change: the model had not read {} yet",
                    files.as_str()
                ));
            }
        }
        Cow::Borrowed(self.fixed_notice())
    }

    /// The notice of a kind whose words never change.
    const fn fixed_notice(self) -> &'static str {
        match self {
            Self::NoProgress => "lulu held this call: it would return what the model already has",
            Self::GatheringStopped => {
                "lulu held this call: the last reads and searches found nothing new, so lulu \
                 turned them off for now"
            }
            Self::Repeated => {
                "lulu held this call: the model already made it, and lulu saw no change since"
            }
            Self::EditRetry => {
                "lulu held this call: the last two edits of this file failed and the model has \
                 not read it since"
            }
            Self::ReadFirst => {
                "lulu held this change: the model had not read this file in this turn"
            }
            Self::TestWhileFailing => {
                "lulu held this change: it edits a test file while a failing check has not \
                 passed since"
            }
            Self::UnknownPackage => {
                "lulu held this command: it installs a package its registry does not have"
            }
            Self::GuideFirst(_) => {
                "lulu held this change: the model had not read the project guide yet"
            }
            Self::PollingJob => {
                "lulu held this call: the model kept reading the same file while a background \
                 job ran, so lulu sent it to wait for the job instead"
            }
        }
    }
}

/// Reads a recorded [`Held`] leniently, for `deserialize_with`: a kind this
/// build does not know (a later build's ninth) reads as none, so the call
/// stays the failure it was recorded as and its turn's other steps still
/// load, rather than the whole turn failing to read.
///
/// # Errors
///
/// Never for an unknown kind; only when the input is not well-formed at all.
pub fn lenient<'de, D>(deserializer: D) -> Result<Option<Held>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = <Option<serde_json::Value> as serde::Deserialize>::deserialize(deserializer)?;
    // A guide hold was recorded as the bare word before it carried a file.
    if value.as_ref().and_then(serde_json::Value::as_str) == Some("guide_first") {
        return Ok(Some(Held::GuideFirst(GuideFiles::none())));
    }
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    #[test]
    fn an_unknown_kind_reads_as_none_and_a_known_one_as_itself() {
        #[derive(serde::Deserialize)]
        struct Rec {
            #[serde(default, deserialize_with = "lenient")]
            held: Option<Held>,
        }
        let read = |text: &str| serde_json::from_str::<Rec>(text).unwrap().held;
        assert_eq!(read(r#"{"held":"repeated"}"#), Some(Held::Repeated));
        assert_eq!(read(r#"{"held":"a_ninth_kind"}"#), None);
        // The guide hold carries its files (a text this process made a hold
        // for; a recorded one it never made reads as no file), and is still
        // read as the bare
        // word an older build recorded.
        let made = GuideFiles::new("AGENTS.md");
        assert_eq!(
            read(r#"{"held":{"guide_first":"AGENTS.md"}}"#),
            Some(Held::GuideFirst(made))
        );
        assert_eq!(
            read(r#"{"held":{"guide_first":"never-made/AGENTS.md"}}"#),
            Some(Held::GuideFirst(GuideFiles::none())),
            "an old record takes no slot"
        );
        assert_eq!(
            read(r#"{"held":"guide_first"}"#),
            Some(Held::GuideFirst(GuideFiles::none()))
        );
        assert_eq!(read(r#"{"held":null}"#), None);
        assert_eq!(read("{}"), None);
    }

    #[test]
    fn every_kind_has_its_own_notice_for_a_person() {
        let notices: std::collections::HashSet<_> =
            Held::ALL.into_iter().map(Held::notice).collect();
        assert_eq!(notices.len(), Held::ALL.len());
        for held in Held::ALL {
            let notice = held.notice();
            assert!(notice.starts_with("lulu held this "), "{notice}");
            // Written for the person, not the model: no instruction to it.
            assert!(!notice.contains("Answer with"), "{notice}");
            assert!(!notice.contains("make the change"), "{notice}");
        }
    }

    /// The guide hold names the files it waits for, and the kinds that ask for
    /// a read are the two that can be merged.
    #[test]
    fn a_guide_hold_names_its_files() {
        let held = Held::GuideFirst(GuideFiles::new("AGENTS.md and web/AGENTS.md"));
        assert_eq!(
            held.notice(),
            "lulu held this change: the model had not read AGENTS.md and web/AGENTS.md yet"
        );
        assert_eq!(
            Held::GuideFirst(GuideFiles::none()).notice(),
            "lulu held this change: the model had not read the project guide yet"
        );
        assert!(held.asks_for_a_read() && Held::ReadFirst.asks_for_a_read());
        assert!(!Held::Repeated.asks_for_a_read());
        assert!(held.same_kind(Held::GuideFirst(GuideFiles::none())));
        assert!(!held.same_kind(Held::ReadFirst));
        // The same text is the same hold, and it round-trips.
        assert_eq!(
            held,
            Held::GuideFirst(GuideFiles::new("AGENTS.md and web/AGENTS.md"))
        );
        let json = serde_json::to_string(&held).unwrap();
        assert_eq!(serde_json::from_str::<Held>(&json).unwrap(), held);
    }

    /// A process that is fed guide names without end keeps a bounded few
    /// texts: past the bound a hold names no file, and a long name is cut.
    #[test]
    fn the_texts_a_process_keeps_are_bounded() {
        let long = "é".repeat(500);
        let kept = Kept::new();
        let text = kept.keep(&long, 3);
        assert!(text.len() <= GuideFiles::LONGEST && text.chars().all(|c| c == 'é'));
        assert_eq!(kept.keep("a/AGENTS.md", 3), "a/AGENTS.md");
        assert_eq!(kept.keep("b/AGENTS.md", 3), "b/AGENTS.md");
        // Past the bound a new text is none, a kept one is still itself.
        assert_eq!(kept.keep("c/AGENTS.md", 3), "");
        assert_eq!(kept.keep("a/AGENTS.md", 3), "a/AGENTS.md");
        assert_eq!(kept.keep("", 3), "");
        // Reading a recorded text takes no slot and finds only what is kept.
        assert_eq!(kept.find("a/AGENTS.md"), "a/AGENTS.md");
        assert_eq!(kept.find("never-kept/AGENTS.md"), "");
        assert_eq!(kept.keep("a/AGENTS.md", 3), "a/AGENTS.md");
    }
}
