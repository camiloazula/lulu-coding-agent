//! A journal lookup: what the model may ask for, and what it found.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::render::render_event;
use super::state::{ends_a_command, MAX_RENDERED_ITEMS};
use super::HistoryEvent;

/// What a journal lookup found: the text the model reads, and whether the
/// matches were cut at the rendered-item limit (more matched than shown).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lookup {
    pub text: String,
    pub capped: bool,
}

// The kinds of journal lookup, said once: the `history_lookup` tool's `kind`
// argument is this enum, so its schema, its decoding and the lookup itself can
// never list different kinds. Plain comments, not rustdoc: the schema is
// derived from the enum, and a doc comment would become model-facing text.
//
// Deserialization is by hand: a kind is read in any case, and the old
// `last_passed_command` is read as `last_successful_test`. Those spellings
// are not advertised: the schema (derived) lists the four names only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum LookupKind {
    // The newest `bash` call that failed.
    LastFailedCommand,
    // The newest `bash` call that passed.
    LastSuccessfulTest,
    // The events that touched one file, named by `value`.
    File,
    // The events whose recorded text holds `value`.
    Search,
}

impl LookupKind {
    /// Every kind, in the order the schema lists them.
    pub const ALL: [Self; 4] = [
        Self::LastFailedCommand,
        Self::LastSuccessfulTest,
        Self::File,
        Self::Search,
    ];

    /// The spelling the argument and the echoed result use (the serde name).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LastFailedCommand => "last_failed_command",
            Self::LastSuccessfulTest => "last_successful_test",
            Self::File => "file",
            Self::Search => "search",
        }
    }

    /// Whether the kind looks for something named by a `value`.
    #[must_use]
    pub const fn takes_value(self) -> bool {
        matches!(self, Self::File | Self::Search)
    }

    /// The kind a model's spelling names: the four names in any case, and
    /// `last_passed_command` for `last_successful_test`. Only the four names
    /// are advertised.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == text)
            .or_else(|| (text == "last_passed_command").then_some(Self::LastSuccessfulTest))
    }
}

impl<'de> Deserialize<'de> for LookupKind {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        const NAMES: &[&str] = &[
            "last_failed_command",
            "last_successful_test",
            "file",
            "search",
        ];
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| serde::de::Error::unknown_variant(&text, NAMES))
    }
}

/// A journal lookup, as the lookup runs it: a [`LookupKind`] and, for the two
/// kinds that look for something, the thing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookupQuery {
    LastFailedCommand,
    LastSuccessfulTest,
    /// The events that touched this path.
    File(String),
    /// The events whose recorded text holds this text, in any case.
    Search(String),
}

/// A `file` or `search` lookup that was given no `value`, or an empty one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissingValue(pub LookupKind);

impl LookupQuery {
    /// The query for `kind` and `value`. A `value` given with a kind that
    /// takes none is ignored; one given to `file` or `search` is trimmed, and
    /// an empty one is as good as none.
    ///
    /// # Errors
    ///
    /// [`MissingValue`] for `file` or `search` without a (non-empty) `value`.
    pub fn new(kind: LookupKind, value: Option<&str>) -> Result<Self, MissingValue> {
        let value = value.map(str::trim).filter(|value| !value.is_empty());
        match (kind, value) {
            (LookupKind::LastFailedCommand, _) => Ok(Self::LastFailedCommand),
            (LookupKind::LastSuccessfulTest, _) => Ok(Self::LastSuccessfulTest),
            (LookupKind::File, Some(value)) => Ok(Self::File(value.to_string())),
            (LookupKind::Search, Some(value)) => Ok(Self::Search(value.to_string())),
            (kind, None) => Err(MissingValue(kind)),
        }
    }

    /// The kind of this query.
    #[must_use]
    pub const fn kind(&self) -> LookupKind {
        match self {
            Self::LastFailedCommand => LookupKind::LastFailedCommand,
            Self::LastSuccessfulTest => LookupKind::LastSuccessfulTest,
            Self::File(_) => LookupKind::File,
            Self::Search(_) => LookupKind::Search,
        }
    }

    /// The path or text this query looks for, when its kind takes one.
    #[must_use]
    pub fn value(&self) -> Option<&str> {
        match self {
            Self::File(value) | Self::Search(value) => Some(value),
            Self::LastFailedCommand | Self::LastSuccessfulTest => None,
        }
    }
}

/// Look up a query in the journal: the single most recent failed or passing
/// command, or every event that matches a `file`/`search` term, newest first.
#[must_use]
pub fn lookup_result(events: &[HistoryEvent], query: &LookupQuery) -> Lookup {
    let whole = |text: String| Lookup {
        text,
        capped: false,
    };
    match query {
        LookupQuery::LastFailedCommand => whole(
            events
                .iter()
                .rev()
                .find(|event| {
                    ends_a_command(event)
                        && (event.status.as_deref() == Some("error")
                            || event.exit_code.is_some_and(|code| code != 0))
                })
                .and_then(render_event)
                .unwrap_or_else(|| "No failed command recorded.".to_string()),
        ),
        LookupQuery::LastSuccessfulTest => whole(
            events
                .iter()
                .rev()
                .find(|event| {
                    ends_a_command(event)
                        && event.status.as_deref() != Some("error")
                        && event.exit_code.is_none_or(|code| code == 0)
                })
                .and_then(render_event)
                .unwrap_or_else(|| "No successful command recorded.".to_string()),
        ),
        LookupQuery::File(path) => lookup_contains(events, path, true),
        LookupQuery::Search(text) => lookup_contains(events, text, false),
    }
}

fn lookup_contains(events: &[HistoryEvent], needle: &str, path_only: bool) -> Lookup {
    let needle = needle.to_ascii_lowercase();
    let mut lines = Vec::new();
    let mut capped = false;
    for event in events.iter().rev() {
        let haystack = if path_only {
            event.path.as_deref().unwrap_or("").to_string()
        } else {
            serde_json::to_string(event).unwrap_or_default()
        };
        if !haystack.to_ascii_lowercase().contains(&needle) {
            continue;
        }
        let Some(line) = render_event(event) else {
            continue;
        };
        // Capped only when a renderable match is left over after a full list.
        if lines.len() == MAX_RENDERED_ITEMS {
            capped = true;
            break;
        }
        lines.push(line);
    }
    let text = if lines.is_empty() {
        "No matching history events recorded.".to_string()
    } else {
        lines.join("\n")
    };
    Lookup { text, capped }
}
