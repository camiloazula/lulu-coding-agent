//! [`SentStore`]: every version of what requests were sent that the reducer
//! keeps, each once, to [`KEPT_BYTES`].

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::conversation::sent::{ToolText, Version};

/// The most bytes the reducer keeps of what requests were sent; past it,
/// the versions no request referred to for longest go first.
pub const KEPT_BYTES: usize = 8 * 1024 * 1024;

/// One piece kept: a text, or a tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::turn) enum Kept {
    Text(Arc<str>),
    Tool(Arc<ToolText>),
}

impl Kept {
    fn bytes(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Tool(tool) => {
                tool.name.len() + tool.description.len() + tool.parameters.to_string().len()
            }
        }
    }
}

/// Every version kept, each once, with when a request last referred to it.
#[derive(Debug)]
pub(in crate::turn) struct SentStore {
    pub(super) kept: HashMap<Version, (Kept, u64, usize)>,
    /// The versions by when a request last referred to them, oldest first.
    order: BTreeMap<u64, Version>,
    bytes: usize,
    pub(super) tick: u64,
    pub(super) bound: usize,
}

impl Default for SentStore {
    fn default() -> Self {
        Self {
            kept: HashMap::new(),
            order: BTreeMap::new(),
            bytes: 0,
            tick: 0,
            bound: KEPT_BYTES,
        }
    }
}

impl SentStore {
    /// `version` is referred to now; kept as `kept` when it was not.
    pub(super) fn refer(&mut self, version: Version, kept: Option<Kept>) {
        self.tick += 1;
        let tick = self.tick;
        if let Some((_, at, _)) = self.kept.get_mut(&version) {
            self.order.remove(at);
            *at = tick;
            self.order.insert(tick, version);
            return;
        }
        let Some(kept) = kept else {
            return;
        };
        let bytes = kept.bytes();
        self.bytes += bytes;
        self.kept.insert(version, (kept, tick, bytes));
        self.order.insert(tick, version);
    }

    /// Let the versions referred to longest ago go while past the bound,
    /// never one referred to at or after `from` (the request just taken).
    pub(super) fn bound(&mut self, from: u64) {
        while self.bytes > self.bound {
            let Some((&tick, &version)) = self.order.iter().next() else {
                return;
            };
            if tick >= from {
                return;
            }
            self.order.remove(&tick);
            if let Some((_, _, bytes)) = self.kept.remove(&version) {
                self.bytes -= bytes;
            }
        }
    }

    pub(super) fn text(&self, version: Version) -> Option<&Arc<str>> {
        match self.kept.get(&version) {
            Some((Kept::Text(text), ..)) => Some(text),
            _ => None,
        }
    }

    pub(super) fn tool(&self, version: Version) -> Option<&Arc<ToolText>> {
        match self.kept.get(&version) {
            Some((Kept::Tool(tool), ..)) => Some(tool),
            _ => None,
        }
    }
}

#[cfg(test)]
impl SentStore {
    /// Every field as text, the versions kept in their order, for
    /// [`super::SentLedger::state_text`].
    pub(super) fn state_text(&self) -> String {
        let mut kept: Vec<_> = self.kept.iter().collect();
        kept.sort_by_key(|(version, _)| **version);
        format!(
            "kept {kept:?} order {:?} bytes {} tick {} bound {}",
            self.order, self.bytes, self.tick, self.bound
        )
    }
}
