//! A call lulu held back: the run's own guards refused to run it, so it is no
//! failure of the tool and no denial of yours.
//!
//! The run marks the end of such a call with a [`Held`]
//! ([`crate::RunEvent::ToolEnd`], [`crate::AgentEvent::ToolEnd`]), a typed
//! marker the reducer reads (`crate::turn`); nothing ever looks for it in the
//! text. The model's own result is the guard's text, written for the model
//! (`docs/design/weak-model-guards.md`); a person reads [`Held::notice`]
//! instead, which says what lulu did and why in words that need no knowledge
//! of the guard.
//!
//! Only a call the run itself refuses before it runs is held. A permission
//! gate's denial is a [`crate::turn::Unfinished::Denied`] or a `denied:`
//! failure, a call whose arguments cannot be read or decoded is a failure of
//! the model's, and a tool that ran and failed stays one. The
//! redundant-result guard holds nothing either: the call ran and its genuine
//! result is what a person sees, only the copy the model reads is replaced.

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
}

impl Held {
    /// Every kind.
    pub const ALL: [Self; 4] = [
        Self::NoProgress,
        Self::GatheringStopped,
        Self::Repeated,
        Self::EditRetry,
    ];

    /// What a person reads under the step: what lulu did and why, in one
    /// line.
    #[must_use]
    pub const fn notice(self) -> &'static str {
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
        }
    }
}

/// Reads a recorded [`Held`] leniently, for `deserialize_with`: a kind this
/// build does not know (a later build's fifth) reads as none, so the call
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
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

#[cfg(test)]
mod tests {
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
        assert_eq!(read(r#"{"held":"a_fifth_kind"}"#), None);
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
}
