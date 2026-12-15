//! What the run takes of each request it sends ([`crate::conversation::sent`]): who added
//! each block (noted by the dispatcher while the capabilities edit the
//! request), the pieces as sent once redaction has run, and the session's
//! last versions, so a piece's text rides with the request's start only when
//! the session has not sent that version before.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use capabilities_core::{RequestEdit, SessionState, TAIL_CONTEXT_CLOSE, TAIL_CONTEXT_OPEN};
use model::{CompletionRequest, Message, Part, Role};

use crate::conversation::sent::{
    RequestSent, SentBlock, SentText, SentTool, Source, ToolText, Version,
};

/// The system suffix and the request's end as they were before a
/// capability edited the request.
pub(crate) struct RequestMark {
    suffix: String,
    tail: Option<String>,
}

impl RequestMark {
    pub(crate) fn of(edit: &RequestEdit<'_>) -> Self {
        Self {
            suffix: edit.system_suffix.clone(),
            tail: tail_text(edit.messages).map(str::to_string),
        }
    }
}

/// What was added to a request, block by block, and by whom, in order.
#[derive(Debug, Default)]
pub(crate) struct Added {
    system: Vec<(Source, String)>,
    tail: Vec<(Source, String)>,
    /// The work ledger, which the run puts at the end before anything else
    /// and may change after the hooks (when it sheds a result it lists).
    ledger: Option<String>,
}

impl Added {
    /// What the capability `name` added since `before`: what the suffix and
    /// the tail grew by, or, when it rewrote rather than appended (a plugin
    /// that replaced the messages, a capability that put its block first),
    /// the whole region it changed.
    pub(crate) fn note(&mut self, name: &str, before: &RequestMark, edit: &RequestEdit<'_>) {
        if let Some(text) = changed(&before.suffix, edit.system_suffix) {
            self.system
                .push((Source::Capability(name.to_string()), text.to_string()));
        }
        let was = before.tail.as_deref().unwrap_or_default();
        if let Some(text) = tail_text(edit.messages).and_then(|tail| changed(was, tail)) {
            self.tail
                .push((Source::Capability(name.to_string()), text.to_string()));
        }
    }

    /// The run itself added `text` at the request's end.
    pub(crate) fn tail_from(&mut self, source: Source, text: &str) {
        if !text.trim().is_empty() {
            self.tail.push((source, text.to_string()));
        }
    }

    /// The work ledger the request ends with, as it was sent.
    pub(crate) fn ledger(&mut self, ledger: Option<&str>) {
        self.ledger = ledger
            .filter(|text| !text.trim().is_empty())
            .map(str::to_string);
    }
}

/// What `now` holds that `was` did not, without the blank lines that join a
/// block to the ones around it: what came after `was` or before it when
/// `was` is whole in `now`, else the region between what the two share at
/// their start and at their end. Never cut inside a character.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn changed<'a>(was: &str, now: &'a str) -> Option<&'a str> {
    let trimmed = |region: &'a str| {
        let region = region.strip_prefix("\n\n").unwrap_or(region);
        let region = region.strip_suffix("\n\n").unwrap_or(region);
        (!region.trim().is_empty()).then_some(region)
    };
    // Grown at its end, or put first: what was there is whole on one side.
    if let Some(added) = now.strip_prefix(was) {
        return trimmed(added);
    }
    if let Some(added) = now.strip_suffix(was) {
        return trimmed(added);
    }
    let mut start = was
        .bytes()
        .zip(now.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !now.is_char_boundary(start) {
        start -= 1;
    }
    let (was, now) = (&was[start..], &now[start..]);
    let mut end = was
        .bytes()
        .rev()
        .zip(now.bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while !now.is_char_boundary(now.len() - end) {
        end -= 1;
    }
    trimmed(&now[..now.len() - end])
}

/// The context at the end of `messages` inside the `context` label
/// ([`TAIL_CONTEXT_OPEN`], [`TAIL_CONTEXT_CLOSE`]): the last part of the
/// last message, when it is the user's and is that block, without the label.
fn tail_text(messages: &[Message]) -> Option<&str> {
    let last = messages.last().filter(|last| last.role == Role::User)?;
    let Some(Part::Text { content }) = last.parts.last() else {
        return None;
    };
    let joined = format!("\n\n{TAIL_CONTEXT_OPEN}\n");
    let alone = format!("{TAIL_CONTEXT_OPEN}\n");
    let closing = format!("\n{TAIL_CONTEXT_CLOSE}");
    content
        .strip_prefix(joined.as_str())
        .or_else(|| content.strip_prefix(alone.as_str()))?
        .strip_suffix(closing.as_str())
}

/// The texts of the parts redaction may change: the system message's and
/// the last message's, as they were before it ran.
pub(crate) struct Unscrubbed {
    texts: Vec<Arc<str>>,
}

impl Unscrubbed {
    pub(crate) fn of(messages: &[Message]) -> Self {
        Self {
            texts: watched(messages).cloned().collect(),
        }
    }

    /// Redaction changed one of them: it replaces a text it scrubs, and
    /// leaves one with nothing to scrub as it was.
    fn changed_in(&self, messages: &[Message]) -> bool {
        let now: Vec<&Arc<str>> = watched(messages).collect();
        now.len() != self.texts.len()
            || now
                .iter()
                .zip(&self.texts)
                .any(|(now, was)| !Arc::ptr_eq(now, was))
    }

    /// Whether `text` is in what was to be sent.
    fn holds(&self, text: &str) -> bool {
        self.texts.iter().any(|whole| whole.contains(text))
    }
}

/// The text parts of the system message and of the last message.
fn watched(messages: &[Message]) -> impl Iterator<Item = &Arc<str>> {
    let system = messages.first().filter(|first| first.role == Role::System);
    let last = messages
        .last()
        .filter(|_| messages.len() > 1 || system.is_none());
    system
        .into_iter()
        .chain(last)
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::Text { content } => Some(content),
            _ => None,
        })
}

/// A request's pieces as sent: the run's own system prompt, the blocks
/// added to it and the blocks at its end, each by who added it.
#[derive(Debug, Default)]
pub(crate) struct Parts {
    system: Arc<str>,
    blocks: Vec<(Source, Arc<str>)>,
    tail: Vec<(Source, Arc<str>)>,
}

impl Parts {
    /// The pieces of a request: `base`, the system prompt before the
    /// capabilities' blocks were folded into it, and what `added` noted,
    /// each one only when it is in what was to be sent (`before`, which a
    /// hook that rewrote the request may have taken it out of). When
    /// redaction changed what is sent (`messages`), each piece is scrubbed
    /// by the same pass, so nothing here is what the model was not sent.
    pub(crate) fn of(base: &str, added: Added, before: &Unscrubbed, messages: &[Message]) -> Self {
        let scrubbed = before.changed_in(messages);
        let sent = |text: &str| -> Arc<str> {
            if scrubbed {
                let mut text = text.to_string();
                redaction::scrub_text(&mut text);
                Arc::from(text)
            } else {
                Arc::from(text)
            }
        };
        let keep = |list: Vec<(Source, String)>| -> Vec<(Source, Arc<str>)> {
            list.into_iter()
                .filter(|(_, text)| before.holds(text))
                .map(|(source, text)| (source, sent(&text)))
                .collect()
        };
        let tail = added
            .ledger
            .map(|ledger| (Source::WorkLedger, ledger))
            .into_iter()
            .chain(added.tail)
            .collect();
        Self {
            system: sent(base),
            blocks: keep(added.system),
            tail: keep(tail),
        }
    }
}

/// The versions a session's last request was sent: a piece's text rides
/// with a request's start when the request before it was not sent that
/// version (a block: from the same source; a tool: anywhere in its tools).
/// Kept in the session's state, so a resumed session, or one after `/clear`,
/// starts with nothing and sends every text once more.
#[derive(Debug, Default)]
pub(crate) struct LastSent {
    system: Option<Version>,
    blocks: HashMap<Source, Version>,
    tail: HashMap<Source, Version>,
    /// The last request's tools: one offered again after it was left out
    /// rides again, since the reducer may have let it go meanwhile.
    tools: HashSet<Version>,
}

impl LastSent {
    const OWNER: &'static str = "agent";
    const NAME: &'static str = "last_sent";

    /// The session's, created on first use.
    pub(crate) fn for_session(state: &SessionState) -> Arc<Mutex<Self>> {
        state.get_or_insert_with(Self::OWNER, Self::NAME, Mutex::default)
    }

    /// What `request`, whose pieces are `parts`, was sent, each text carried
    /// when this session had not sent its version before; and now it has.
    pub(crate) fn sent(&mut self, parts: &Parts, request: &CompletionRequest) -> RequestSent {
        let version = Version::of_text(&parts.system);
        let system = SentText {
            version,
            bytes: parts.system.len(),
            text: (self.system != Some(version)).then(|| parts.system.clone()),
        };
        self.system = Some(version);
        let blocks = Self::blocks(&mut self.blocks, &parts.blocks);
        let tail = Self::blocks(&mut self.tail, &parts.tail);
        let mut offered = HashSet::with_capacity(request.tools.len());
        let tools = request
            .tools
            .iter()
            .map(|tool| {
                let version = Version::of_tool(&tool.name, &tool.description, &tool.parameters);
                offered.insert(version);
                let new = !self.tools.contains(&version);
                SentTool {
                    name: Arc::from(tool.name.as_str()),
                    version,
                    tool: new.then(|| {
                        Arc::new(ToolText {
                            name: tool.name.clone(),
                            description: tool.description.clone(),
                            parameters: tool.parameters.clone(),
                        })
                    }),
                }
            })
            .collect();
        self.tools = offered;
        RequestSent {
            system,
            blocks,
            tools,
            tail,
            reasoning: request.reasoning.clone(),
            max_tokens: request.max_tokens,
            tool_choice: request.tool_choice,
        }
    }

    /// `parts` as sent, each carried when `last` held another version for
    /// its source; `last` then holds these.
    fn blocks(last: &mut HashMap<Source, Version>, parts: &[(Source, Arc<str>)]) -> Vec<SentBlock> {
        let blocks: Vec<SentBlock> = parts
            .iter()
            .map(|(source, text)| {
                let version = Version::of_text(text);
                SentBlock {
                    source: source.clone(),
                    version,
                    bytes: text.len(),
                    text: (last.get(source) != Some(&version)).then(|| text.clone()),
                }
            })
            .collect();
        *last = blocks
            .iter()
            .map(|block| (block.source.clone(), block.version))
            .collect();
        blocks
    }
}

#[cfg(test)]
mod tests;
