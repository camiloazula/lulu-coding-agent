//! What a request was sent (`docs/design/system-prompt.md`, "What the trace
//! shows of a request"): the system prompt as the run composed it, the blocks
//! the capabilities added to it, the tools it offered, the context added at
//! its end for it alone, and how it asked to be answered. The run says it
//! with each request's start ([`crate::AgentEvent::RequestStart`]), after
//! redaction: nothing here is a text the model was not sent.
//!
//! Each piece has a [`Version`], a hash of what was sent, so "changed since
//! the last request" is a comparison of two keys. A piece's text rides with
//! the event only when the session's request before it was not sent that
//! version: an unchanged system prompt of 4,000 tokens is not carried again
//! on every request. The reducer keeps each version once
//! ([`crate::turn::trace`]) and reads a request's pieces by their keys.

use std::fmt;
use std::sync::Arc;

use sha2::{Digest as _, Sha256};

/// A version of something a request was sent: the first 128 bits of the
/// SHA-256 of what was sent, the same key in every process and release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Version(pub u128);

impl Version {
    /// The version of `text`.
    #[must_use]
    pub fn of_text(text: &str) -> Self {
        Self::of(&[b"text", text.as_bytes()])
    }

    /// The version of a thought the trace keeps whole: a key of its own, so
    /// it never meets a text a request was sent that reads the same.
    #[must_use]
    pub fn of_thought(text: &str) -> Self {
        Self::of(&[b"thought", text.as_bytes()])
    }

    /// The version of a tool as the model reads it: its name, its
    /// description and its parameters' schema.
    #[must_use]
    pub fn of_tool(name: &str, description: &str, parameters: &serde_json::Value) -> Self {
        let schema = serde_json::to_vec(parameters).unwrap_or_default();
        Self::of(&[b"tool", name.as_bytes(), description.as_bytes(), &schema])
    }

    /// `parts`, each length-prefixed so no two lists hash alike by moving a
    /// boundary.
    fn of(parts: &[&[u8]]) -> Self {
        let mut hasher = Sha256::new();
        for part in parts {
            hasher.update((part.len() as u64).to_le_bytes());
            hasher.update(part);
        }
        let digest = hasher.finalize();
        let mut first = [0u8; 16];
        first.copy_from_slice(&digest[..16]);
        Self(u128::from_be_bytes(first))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:032x}", self.0)
    }
}

impl Version {
    /// The version its 32 hex digits ([`fmt::Display`]) name, or `None`.
    #[must_use]
    pub fn parse(hex: &str) -> Option<Self> {
        (hex.len() == 32)
            .then(|| u128::from_str_radix(hex, 16).ok())
            .flatten()
            .map(Self)
    }
}

/// A version is kept on disk as its 32 hex digits: a session's trace
/// record refers to the texts it keeps by them.
impl serde::Serialize for Version {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for Version {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let hex = String::deserialize(deserializer)?;
        Self::parse(&hex).ok_or_else(|| serde::de::Error::custom("not a version"))
    }
}

/// Who added a block to a request.
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// A capability, by its name (`workspace-context`, `memory`); every
    /// plugin's block is the `plugins` capability's.
    Capability(String),
    /// The run's own list of what the turn has done so far.
    WorkLedger,
    /// The run's note of a change you reverted since the last answer.
    RevertNote,
}

impl Source {
    /// Who added it, in words: the capability's name, `work ledger`,
    /// `revert note`.
    #[must_use]
    pub fn words(&self) -> &str {
        match self {
            Self::Capability(name) => name,
            Self::WorkLedger => "work ledger",
            Self::RevertNote => "revert note",
        }
    }
}

/// A tool as a request offered it: what the model reads of it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ToolText {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
}

impl ToolText {
    /// The tool, as the reader of a trace reads it: its name, its
    /// description, then its parameters' schema laid out, each line of it
    /// indented.
    #[must_use]
    pub fn text(&self) -> String {
        let schema = serde_json::to_string_pretty(&self.parameters).unwrap_or_default();
        let mut text = self.name.clone();
        for line in self.description.lines() {
            text.push_str("\n  ");
            text.push_str(line);
        }
        for line in schema.lines() {
            text.push_str("\n    ");
            text.push_str(line);
        }
        text
    }
}

/// A text a request was sent (its system prompt): its version, its size in
/// bytes, and the text itself when the session's last request was not sent
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentText {
    pub version: Version,
    pub bytes: usize,
    pub text: Option<Arc<str>>,
}

/// A block a request was sent, and who added it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentBlock {
    pub source: Source,
    pub version: Version,
    pub bytes: usize,
    pub text: Option<Arc<str>>,
}

/// A tool a request offered, by its name and version; what it is, when the
/// session's last request did not offer that version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentTool {
    pub name: Arc<str>,
    pub version: Version,
    pub tool: Option<Arc<ToolText>>,
}

/// What one request was sent, after redaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestSent {
    /// The system prompt the run composed, without what the capabilities
    /// added to it.
    pub system: SentText,
    /// What the capabilities added to the system prompt, in order: the
    /// same on every request of a turn (the workspace block, the skills
    /// index, the tool-search note).
    pub blocks: Vec<SentBlock>,
    /// The tools offered, in the order offered.
    pub tools: Vec<SentTool>,
    /// The context added at the request's end for it alone, in order: the
    /// work ledger, a revert note, then what the capabilities added (the
    /// memory's recall, the files read).
    pub tail: Vec<SentBlock>,
    pub reasoning: Option<model::Reasoning>,
    pub max_tokens: Option<u32>,
    pub tool_choice: model::ToolChoice,
}

impl RequestSent {
    /// A request sent `system` and nothing else, every text carried: what a
    /// run with no capabilities sends first. For tests and scripted
    /// sessions.
    #[must_use]
    pub fn of_system(system: &str) -> Self {
        Self {
            system: SentText {
                version: Version::of_text(system),
                bytes: system.len(),
                text: Some(Arc::from(system)),
            },
            blocks: Vec::new(),
            tools: Vec::new(),
            tail: Vec::new(),
            reasoning: None,
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        }
    }

    /// This request with `tool` offered too, carried.
    #[must_use]
    pub fn with_tool(mut self, name: &str, description: &str) -> Self {
        let tool = ToolText {
            name: name.to_string(),
            description: description.to_string(),
            parameters: serde_json::json!({"type": "object"}),
        };
        self.tools.push(SentTool {
            name: Arc::from(name),
            version: Version::of_tool(&tool.name, &tool.description, &tool.parameters),
            tool: Some(Arc::new(tool)),
        });
        self
    }

    /// This request with a block `source` added to its system prompt
    /// (`tail`: at its end instead), carried.
    #[must_use]
    pub fn with_block(mut self, source: Source, text: &str, tail: bool) -> Self {
        let block = SentBlock {
            source,
            version: Version::of_text(text),
            bytes: text.len(),
            text: Some(Arc::from(text)),
        };
        if tail {
            self.tail.push(block);
        } else {
            self.blocks.push(block);
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_the_same_for_the_same_text_and_differs_for_another() {
        assert_eq!(Version::of_text("a"), Version::of_text("a"));
        assert_ne!(Version::of_text("a"), Version::of_text("b"));
        // Fixed across processes and releases: a key a saved record can keep.
        assert_eq!(
            Version::of_text("").to_string().len(),
            32,
            "128 bits, in hex"
        );
        let object = serde_json::json!({"type": "object"});
        let tool = |description: &str| Version::of_tool("read", description, &object);
        assert_eq!(tool("x"), tool("x"));
        assert_ne!(tool("x"), tool("y"));
        let wider = serde_json::json!({"type": "object", "required": ["path"]});
        assert_ne!(tool("x"), Version::of_tool("read", "x", &wider));
        // A boundary moved between two parts is another tool.
        assert_ne!(
            Version::of_tool("ab", "c", &object),
            Version::of_tool("a", "bc", &object)
        );
    }
}
