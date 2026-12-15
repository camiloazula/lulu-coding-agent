//! The nodes the trace draws beside the model's own chain
//! (`docs/design/frontends.md`, "The trace of a conversation", the table of
//! node kinds): lulu speaking to the model on its own ([`NudgeFacts`]), a
//! change to the session ([`Change`]), what was shed to fit the window or
//! compacted ([`ContextAside`]), what the reducer could not place
//! ([`Unplaced`]), and a call a hook rewrote ([`RewrittenCall`]). Their words are here, so every
//! frontend that draws the trace says the same.

use model::{ModelRef, ToolLabel};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Fact;
use crate::{present, NudgeKind};

/// A call of the conversation, by what no other call shares: the turn it
/// was made in (from 0), the id it was given, and how many calls of that
/// turn had that id before it. An engine may number its calls from `call_0`
/// in every reply, and a resumed run may give an id again; the model and
/// ACP are still sent the id alone.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CallRef {
    pub turn: usize,
    pub id: String,
    pub nth: usize,
}

impl CallRef {
    /// The first call of turn `turn` with `id`.
    #[must_use]
    pub fn new(turn: usize, id: impl Into<String>) -> Self {
        Self {
            turn,
            id: id.into(),
            nth: 0,
        }
    }
}

/// What a Nudge node is: why lulu spoke to the model, and what it sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NudgeFacts {
    pub kind: NudgeKind,
    /// What lulu added, as the model was sent it; `None` when it sent the
    /// same request again with nothing added.
    pub text: Option<String>,
    /// The calls a broken stream was writing, discarded.
    pub calls: Vec<String>,
}

impl NudgeFacts {
    /// The facts on its page: why, how it was sent, the calls it discarded.
    #[must_use]
    pub fn facts(&self, after: Option<u32>) -> Vec<Fact> {
        let mut facts = vec![Fact::new("Why", self.kind.reason())];
        facts.push(Fact::new(
            "Sent as",
            if self.kind.recorded_only() {
                "not sent to the model: recorded here only"
            } else if self.text.is_some() {
                "a message to the model"
            } else {
                "the same request again, nothing added"
            },
        ));
        if !self.calls.is_empty() {
            facts.push(Fact::list("Discarded", &self.calls, "call", "calls"));
        }
        if let Some(n) = after {
            facts.push(Fact::new("After", format!("Request {n}")));
        }
        facts
    }
}

/// The permission mode's setting, as the permission capability names it
/// (`capability_permission::MODE_SETTING`, a test holds them the same).
const MODE_SETTING: &str = "mode";

/// A live setting of a session, by its name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingName {
    /// The permission mode.
    Mode,
    Effort,
    Thinking,
    Profile,
    /// A setting a capability offers that the trace has no word of its own
    /// for, by its name.
    Other(String),
}

impl SettingName {
    /// The setting called `name` (`AgentEvent::SessionSettingChanged`).
    #[must_use]
    pub fn named(name: &str) -> Self {
        match name {
            MODE_SETTING => Self::Mode,
            crate::EFFORT_SETTING => Self::Effort,
            crate::THINKING_SETTING => Self::Thinking,
            crate::PROFILE_SETTING => Self::Profile,
            other => Self::Other(other.to_string()),
        }
    }

    /// Its name with a capital, as a node's word begins.
    #[must_use]
    pub fn word(&self) -> String {
        match self {
            Self::Mode => "Mode".to_string(),
            Self::Effort => "Effort".to_string(),
            Self::Thinking => "Thinking".to_string(),
            Self::Profile => "Profile".to_string(),
            Self::Other(name) => {
                let mut chars = name.chars();
                chars.next().map_or_else(String::new, |first| {
                    first.to_uppercase().chain(chars).collect()
                })
            }
        }
    }
}

/// Which way a rebuild changed tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolChange {
    Added,
    Removed,
    /// Its definition (its description or its parameters) changed.
    Changed,
}

/// A change to the session the trace draws as a Setting node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    /// The agent's model, before and after.
    Model {
        was: Option<ModelRef>,
        is: Option<ModelRef>,
    },
    /// A live setting the session chose: `is` now, `was` before when known.
    Setting {
        setting: SettingName,
        was: Option<String>,
        is: String,
    },
    /// A new default reached the agent, and the session keeps `value`, the
    /// one it ran at.
    Kept { setting: SettingName, value: String },
    /// Tools a rebuild added, removed or changed, by name.
    Tools { how: ToolChange, names: Vec<String> },
}

/// Tools a change names, as its title: the one tool by name; many from one
/// MCP server by the server and how many (`lulu-chrome · 32 tools`); else
/// how many. A card's title and a caption stay one line.
fn tools_title(names: &[String]) -> String {
    if let [one] = names {
        return one.clone();
    }
    let count = present::count_of(names.len(), "tool", "tools");
    match super::list_groups(names).as_slice() {
        [group] => group.label().map_or_else(
            || count.clone(),
            |label| format!("{label}{}{count}", present::FACT_SEPARATOR),
        ),
        _ => count,
    }
}

/// A model as a Setting node names it: its id, and its provider after.
fn model_words(model: Option<&ModelRef>) -> String {
    model.map_or_else(
        || "none".to_string(),
        |model| format!("{} ({})", model.id, model.provider),
    )
}

impl Change {
    /// The node's word: `Model changed`, `Mode kept`, `Tool removed`.
    #[must_use]
    pub fn word(&self) -> String {
        match self {
            Self::Model { .. } => "Model changed".to_string(),
            Self::Setting { setting, .. } => format!("{} changed", setting.word()),
            Self::Kept { setting, .. } => format!("{} kept", setting.word()),
            Self::Tools { how, names } => {
                let noun = if names.len() == 1 { "Tool" } else { "Tools" };
                let verb = match how {
                    ToolChange::Added => "added",
                    ToolChange::Removed => "removed",
                    ToolChange::Changed => "changed",
                };
                format!("{noun} {verb}")
            }
        }
    }

    /// The node's title: `deepseek-flash → nemotron`, `auto → bypass`, the
    /// tools by name.
    #[must_use]
    pub fn title(&self) -> String {
        match self {
            Self::Model { was, is } => {
                let id = |model: &Option<ModelRef>| {
                    model
                        .as_ref()
                        .map_or_else(|| "none".to_string(), |model| model.id.clone())
                };
                format!("{} → {}", id(was), id(is))
            }
            Self::Setting { was, is, .. } => match was {
                Some(was) => format!("{was} → {is}"),
                None => is.clone(),
            },
            Self::Kept { value, .. } => value.clone(),
            Self::Tools { names, .. } => tools_title(names),
        }
    }

    /// The facts on its page: what it was and is, or the tools, and what it
    /// applies to. `after_turn` when it happened after the turn it is drawn
    /// in had ended (it applies from the next).
    #[must_use]
    pub fn facts(&self, after_turn: bool) -> Vec<Fact> {
        let mut facts = match self {
            Self::Model { was, is } => vec![
                Fact::new("Was", model_words(was.as_ref())),
                Fact::new("Is", model_words(is.as_ref())),
            ],
            Self::Setting { was, is, .. } => vec![
                match was {
                    Some(was) => Fact::new("Was", was.clone()),
                    None => Fact::new("Was", present::NOT_REPORTED).toned(super::FactTone::Quiet),
                },
                Fact::new("Is", is.clone()),
            ],
            Self::Kept { value, .. } => vec![
                Fact::new("Kept", value.clone()),
                Fact::new("Why", "a new default reaches new sessions only"),
            ],
            Self::Tools { names, how } => vec![Fact::list(
                match how {
                    ToolChange::Added => "Added",
                    ToolChange::Removed => "Removed",
                    ToolChange::Changed => "Changed",
                },
                names,
                "tool",
                "tools",
            )],
        };
        facts.push(Fact::new(
            "Applies from",
            if after_turn {
                "the next turn"
            } else {
                "the next request"
            },
        ));
        facts
    }
}

/// What a request was shed of to fit the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShedFacts {
    /// The request it was shed for, by its number in its turn.
    pub request: u32,
    /// How many tool results were cut to a stub.
    pub results: usize,
    /// About how many tokens that freed.
    pub tokens: usize,
    /// The calls whose results were cut, by their labels, one a result.
    pub calls: Vec<String>,
}

/// What a Context aside is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextAside {
    /// The conversation was compacted (or is being), with the model call
    /// that wrote its summary when one did.
    Compaction {
        summary: Option<capabilities_core::SummaryCall>,
    },
    /// Old tool output was shed from a request to fit the window.
    Shed(ShedFacts),
    /// The server cut the request, or the run cut a thought or a reply.
    Cut,
}

impl ContextAside {
    /// The facts on its page, beyond its time.
    #[must_use]
    pub fn facts(&self) -> Vec<Fact> {
        match self {
            Self::Compaction { summary: None } | Self::Cut => Vec::new(),
            Self::Compaction {
                summary: Some(call),
            } => vec![
                Fact::new("Summary by", call.model.clone()),
                Fact::new("Summary took", present::duration(call.took_ms)),
                Fact::new(
                    "Summary tokens",
                    present::tokens_in_out(
                        u64::from(call.input_tokens),
                        u64::from(call.output_tokens),
                    ),
                ),
            ],
            Self::Shed(shed) => {
                let mut facts = vec![
                    Fact::new("Shed", present::shed_results(shed.results)),
                    Fact::new(
                        "Freed",
                        format!("{} tokens", present::tokens(shed.tokens as u64)),
                    ),
                    Fact::new("Why", "the request neared the context window"),
                ];
                if !shed.calls.is_empty() {
                    facts.push(Fact::list("Calls", &shed.calls, "call", "calls"));
                }
                facts
            }
        }
    }
}

/// What the reducer could not place in a turn's trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unplaced {
    /// A call's end, with no start for it.
    CallEnd,
    /// A wait on you on a call the trace has no node for.
    Wait,
    /// A thought or text that streamed before any request.
    Part,
    /// An event of a turn's that came with no turn open.
    OutsideTurn,
}

impl Unplaced {
    /// What it is, as its page lists it.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::CallEnd => "a call's end with no start",
            Self::Wait => "a wait on a call that is not drawn",
            Self::Part => "text or a thought before any request",
            Self::OutsideTurn => "an event of a turn's with no turn open",
        }
    }
}

/// A call whose arguments a hook rewrote before it ran: what the model sent,
/// and what ran, each as JSON on one line with secrets redacted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RewrittenCall {
    /// The model's own label.
    pub label: ToolLabel,
    /// The model's own arguments.
    pub args: String,
    /// The arguments that ran.
    pub ran: String,
}

impl RewrittenCall {
    /// The rewrite of a call the model sent as `label` and `args`, run with
    /// `ran`: both arguments redacted as they are kept, so no reader of the
    /// trace is shown a secret either held.
    #[must_use]
    pub fn of(label: ToolLabel, args: &Value, ran: &Value) -> Self {
        Self {
            label,
            args: Self::shown(args),
            ran: Self::shown(ran),
        }
    }

    /// `args` as a rewrite keeps them: JSON on one line, secrets redacted.
    #[must_use]
    pub fn shown(args: &Value) -> String {
        let mut text = serde_json::to_string(args).unwrap_or_default();
        redaction::scrub_text(&mut text);
        text
    }

    /// The facts a rewritten call adds: that it was, and before and after.
    #[must_use]
    pub fn facts(&self) -> Vec<Fact> {
        vec![
            Fact::new("Rewritten", "by a hook, before it ran"),
            Fact::new("Model sent", self.args.clone()),
            Fact::new("Ran with", self.ran.clone()),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A note lulu only recorded is not said to have been sent to the model,
    /// though it has text; a note it sent is.
    #[test]
    fn a_recorded_only_nudge_is_not_said_to_be_sent() {
        let sent_as = |kind: NudgeKind, text: Option<&str>| {
            NudgeFacts {
                kind,
                text: text.map(str::to_string),
                calls: Vec::new(),
            }
            .facts(None)
            .into_iter()
            .find(|fact| fact.name == "Sent as")
            .map(|fact| fact.value)
            .expect("a Sent as fact")
        };
        for kind in [NudgeKind::JobEndedEarlier, NudgeKind::JobStopped] {
            let said = sent_as(kind, Some("job 1 ended"));
            assert!(said.contains("not sent to the model"), "{kind:?}: {said}");
            assert!(!said.contains("a message to the model"), "{said}");
        }
        assert_eq!(
            sent_as(NudgeKind::Announced, Some("go on")),
            "a message to the model"
        );
        assert_eq!(
            sent_as(NudgeKind::Resent, None),
            "the same request again, nothing added"
        );
    }

    #[test]
    fn a_setting_is_named_as_its_capability_names_it() {
        assert_eq!(MODE_SETTING, capability_permission::MODE_SETTING);
        assert_eq!(SettingName::named("mode"), SettingName::Mode);
        assert_eq!(
            SettingName::named(crate::EFFORT_SETTING),
            SettingName::Effort
        );
        assert_eq!(
            SettingName::named("style").word(),
            "Style",
            "a setting with no word of its own is named by its name"
        );
    }
}
