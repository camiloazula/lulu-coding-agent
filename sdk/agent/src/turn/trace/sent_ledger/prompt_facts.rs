//! What a Prompt node says of the request it stands before: what changed
//! since the request before, and its system prompt, tools and blocks in
//! numbers.

use serde::{Deserialize, Serialize};

use super::super::sent_page::tokens_in;
use super::super::{Fact, FactTone};
use crate::present;

/// What a Prompt node says: what changed since the request before, and
/// the request's system prompt, tools and blocks in numbers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptFacts {
    /// The request it was sent with (its number in its turn).
    pub n: u32,
    /// The conversation's first request: nothing came before it.
    pub initial: bool,
    /// What changed since the request before: the system prompt, the tool
    /// set, the blocks added to the system prompt.
    pub system: bool,
    pub tools: bool,
    pub context: bool,
    /// The request before it: its turn (from 0) when one was open, its
    /// number.
    pub since: Option<(Option<usize>, u32)>,
    /// The system prompt's size: bytes, estimated tokens, lines (`None`
    /// when it is not kept).
    pub system_bytes: usize,
    pub system_lines: Option<usize>,
    /// Lines of the system prompt added and removed since the request
    /// before, when it changed and both versions are kept.
    pub lines: Option<(usize, usize)>,
    /// The tools offered, and by name those added, removed and changed.
    pub offered: usize,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<String>,
    /// Who added the blocks of the system prompt, and whose changed (one
    /// added or taken away included).
    pub blocks: Vec<String>,
    pub blocks_changed: Vec<String>,
    pub reasoning: String,
    pub tool_choice: model::ToolChoice,
}

impl PromptFacts {
    /// The node's title: [`present::INITIAL_PROMPT`], or what changed.
    #[must_use]
    pub fn title(&self) -> String {
        if self.initial {
            present::INITIAL_PROMPT.to_string()
        } else {
            present::prompt_updated(self.system, self.tools, self.context)
        }
    }

    /// The system prompt's estimated tokens.
    #[must_use]
    pub fn system_tokens(&self) -> usize {
        self.system_bytes.div_ceil(model::estimate::BYTES_PER_TOKEN)
    }

    /// What qualifies the node's card: `4.2k · 24 tools` for the first,
    /// what changed in numbers after (`1 line · −1 tool · 1 block`).
    #[must_use]
    pub fn meta(&self) -> String {
        if self.initial {
            return format!(
                "{}{}{}",
                tokens_in(self.system_bytes),
                present::FACT_SEPARATOR,
                present::count_of(self.offered, "tool", "tools")
            );
        }
        let mut parts = Vec::new();
        if self.system {
            parts.push(match self.lines {
                Some((added, removed)) => present::count_of(added.max(removed), "line", "lines"),
                None => "system prompt".to_string(),
            });
        }
        if !self.added.is_empty() {
            parts.push(format!(
                "+{}",
                present::count_of(self.added.len(), "tool", "tools")
            ));
        }
        if !self.removed.is_empty() {
            parts.push(format!(
                "−{}",
                present::count_of(self.removed.len(), "tool", "tools")
            ));
        }
        if !self.changed.is_empty() {
            parts.push(format!(
                "{} changed",
                present::count_of(self.changed.len(), "tool", "tools")
            ));
        }
        if self.context {
            parts.push(present::count_of(
                self.blocks_changed.len(),
                "block",
                "blocks",
            ));
        }
        parts.join(present::FACT_SEPARATOR)
    }

    /// Where the request before it is, in words.
    fn since_words(&self) -> Option<String> {
        let (turn, n) = self.since?;
        Some(match turn {
            Some(turn) => present::request_place(turn, n),
            None => format!("request {n}"),
        })
    }

    /// The caption's facts: since when, and what changed in a line; the
    /// first node's sizes. Never a payload.
    pub(in crate::turn::trace) fn caption(&self) -> Vec<Fact> {
        let mut facts = Vec::new();
        if self.initial {
            facts.push(Fact::new(
                "System prompt",
                format!("{} tokens", tokens_in(self.system_bytes)),
            ));
            facts.push(Fact::new("Tools", format!("{} offered", self.offered)));
        } else {
            facts.extend(self.since_words().map(|since| Fact::new("Since", since)));
            facts.push(Fact::new("Changed", self.meta()));
        }
        facts
    }

    /// The facts of its page: since when, the system prompt's size and what
    /// changed of it, the tools offered and those added, removed and
    /// changed, the blocks and those that changed, the reasoning and the
    /// tool choice.
    pub(in crate::turn::trace) fn facts(&self) -> Vec<Fact> {
        let mut facts = Vec::new();
        facts.extend(self.since_words().map(|since| Fact::new("Since", since)));
        let size = {
            let tokens = format!("{} tokens", tokens_in(self.system_bytes));
            match self.system_lines {
                Some(lines) => format!(
                    "{tokens}{}{}",
                    present::FACT_SEPARATOR,
                    present::count_of(lines, "line", "lines")
                ),
                None => tokens,
            }
        };
        let system = if self.initial || !self.system {
            size
        } else {
            let changed = match self.lines {
                Some((added, removed)) => format!(
                    "{} changed",
                    present::count_of(added.max(removed), "line", "lines")
                ),
                None => "changed".to_string(),
            };
            format!("{changed}{}{size}", present::FACT_SEPARATOR)
        };
        facts.push(Fact::new("System prompt", system));
        let mut tools = vec![format!("{} offered", self.offered)];
        for (names, word) in [
            (&self.added, "added"),
            (&self.removed, "removed"),
            (&self.changed, "changed"),
        ] {
            if !names.is_empty() {
                tools.push(format!("{} {word}", names.len()));
            }
        }
        facts.push(Fact::new("Tools", tools.join(present::FACT_SEPARATOR)));
        for (names, name) in [
            (&self.added, "Added"),
            (&self.removed, "Removed"),
            (&self.changed, "Changed"),
        ] {
            if !names.is_empty() {
                facts.push(Fact::list(name, names, "tool", "tools"));
            }
        }
        facts.push(if self.blocks.is_empty() {
            Fact::new("Context", "none").toned(FactTone::Quiet)
        } else {
            Fact::list("Context", &self.blocks, "block", "blocks")
        });
        if !self.blocks_changed.is_empty() {
            facts.push(Fact::list(
                "Context changed",
                &self.blocks_changed,
                "block",
                "blocks",
            ));
        }
        facts.push(Fact::new("Reasoning", self.reasoning.clone()));
        facts.push(Fact::new(
            "Tool choice",
            present::tool_choice_words(self.tool_choice),
        ));
        facts
    }
}
