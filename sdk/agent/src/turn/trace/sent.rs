//! What each request was sent (`docs/design/system-prompt.md`, "What the
//! trace shows of a request"), as the reducer keeps it: every distinct system
//! prompt, tool and block once, to a bound in bytes, and each request by the
//! versions it was sent. A request whose system prompt, tool set or blocks
//! differ from the request before it (or the conversation's first) gets a
//! Prompt node ([`super::NodeKind::Prompt`]) just before it on the spine;
//! the blocks added at a request's end change on most requests and make no
//! node: its own page lists them.
//!
//! A version the bound let go is said to be gone (`present::SENT_NOT_KEPT`),
//! never shown as another.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{Fact, FactTone, NodeId};
use crate::present::{self, FileChange};
use crate::sent::{RequestSent, Source, ToolText, Version};
use crate::turn::detail::{Content, Row, Tone};
use crate::turn::Transcript;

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
    kept: HashMap<Version, (Kept, u64, usize)>,
    /// The versions by when a request last referred to them, oldest first.
    order: BTreeMap<u64, Version>,
    bytes: usize,
    tick: u64,
    bound: usize,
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
    fn refer(&mut self, version: Version, kept: Option<Kept>) {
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
    fn bound(&mut self, from: u64) {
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

    fn text(&self, version: Version) -> Option<&Arc<str>> {
        match self.kept.get(&version) {
            Some((Kept::Text(text), ..)) => Some(text),
            _ => None,
        }
    }

    fn tool(&self, version: Version) -> Option<&Arc<ToolText>> {
        match self.kept.get(&version) {
            Some((Kept::Tool(tool), ..)) => Some(tool),
            _ => None,
        }
    }
}

/// A block by who added it, its version and its size.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::turn) struct BlockRef {
    source: Source,
    version: Version,
    bytes: usize,
}

/// A tool by its name and version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::turn) struct ToolRef {
    name: Arc<str>,
    version: Version,
}

/// Where a piece of a request was first sent as it is: the request (its
/// turn, when one was open, and its number) and the Prompt node that says
/// so, when there is one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentOrigin {
    pub turn: Option<usize>,
    pub n: u32,
    pub node: Option<NodeId>,
}

/// What one request was sent, by version.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(in crate::turn) struct SentRefs {
    system: (Version, usize),
    blocks: Arc<[BlockRef]>,
    tools: Arc<[ToolRef]>,
    tail: Vec<BlockRef>,
    reasoning: Option<model::Reasoning>,
    max_tokens: Option<u32>,
    tool_choice: model::ToolChoice,
    /// Where its system prompt, its tools and its blocks were first sent
    /// as they are.
    from: [SentOrigin; 3],
}

impl SentRefs {
    /// Where its pieces were first sent, read through `turn` (a turn's
    /// index) and `node` (a Prompt node of that turn): what a saved record
    /// read back does to them. An origin in a turn that is not there any
    /// more keeps its request's number alone.
    pub(in crate::turn) fn renumber(
        &mut self,
        node: &impl Fn(Option<usize>, NodeId) -> Option<NodeId>,
        turn: &impl Fn(Option<usize>) -> Option<usize>,
    ) {
        for origin in &mut self.from {
            let was = origin.turn;
            origin.turn = was.and_then(|at| turn(Some(at)));
            origin.node = match (origin.turn, origin.node) {
                (Some(_), Some(id)) => node(was, id),
                _ => None,
            };
        }
    }

    /// Every version it refers to.
    pub(in crate::turn) fn versions(&self) -> impl Iterator<Item = Version> + '_ {
        std::iter::once(self.system.0)
            .chain(self.blocks.iter().map(|block| block.version))
            .chain(self.tools.iter().map(|tool| tool.version))
            .chain(self.tail.iter().map(|block| block.version))
    }
}

/// The pieces a Prompt node is about, as indexes into [`SentRefs::from`].
const SYSTEM: usize = 0;
const TOOLS: usize = 1;
const CONTEXT: usize = 2;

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
    pub(super) fn caption(&self) -> Vec<Fact> {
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
    pub(super) fn facts(&self) -> Vec<Fact> {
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

/// The conversation's record of what its requests were sent.
#[derive(Debug, Default)]
pub(in crate::turn) struct SentLedger {
    store: SentStore,
    /// The last request taken, and where it was.
    last: Option<(SentRefs, Option<usize>, u32)>,
}

impl SentLedger {
    /// What `version` is, while it is kept.
    pub(in crate::turn) fn piece(&self, version: Version) -> Option<Kept> {
        self.store.kept.get(&version).map(|(kept, ..)| kept.clone())
    }

    /// Keep `kept` as `version` (a saved record read back), to the bound.
    pub(in crate::turn) fn keep(&mut self, version: Version, kept: Kept) {
        let from = self.store.tick + 1;
        self.store.refer(version, Some(kept));
        self.store.bound(from);
    }

    /// Forget the last request taken: the next is the conversation's first,
    /// as it is for a run that loads a saved session with nothing sent. What
    /// is kept stays, for the pages of the turns read back.
    pub(in crate::turn) fn start_over(&mut self) {
        self.last = None;
    }
}

/// What [`Transcript::take_sent`] gives the request's record: what it was
/// sent, and its Prompt node when it makes one.
pub(in crate::turn) struct Taken {
    pub(super) refs: SentRefs,
    pub(super) prompt: Option<TakenPrompt>,
}

pub(in crate::turn) struct TakenPrompt {
    pub(super) id: NodeId,
    pub(super) facts: PromptFacts,
    pub(super) refs: SentRefs,
    pub(super) before: Option<SentRefs>,
}

/// Which of `a`'s names are not `b`'s.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn missing(a: &[ToolRef], b: &[ToolRef]) -> Vec<String> {
    a.iter()
        .filter(|tool| !b.iter().any(|other| other.name == tool.name))
        .map(|tool| tool.name.to_string())
        .collect()
}

impl Transcript {
    /// Keep what request `n` was sent (`sent`): the texts it carries, each
    /// version once, and the request by its versions. It gets a Prompt node
    /// when a turn is open and it is the conversation's first request, or
    /// its system prompt, tool set or blocks differ from the request
    /// before.
    pub(in crate::turn) fn take_sent(&mut self, n: u32, sent: &RequestSent) -> Taken {
        let turn = self
            .marks
            .len()
            .checked_sub(1)
            .filter(|last| self.marks[*last].ended.is_none());
        let store = &mut self.sent.store;
        let first_tick = store.tick + 1;
        store.refer(
            sent.system.version,
            sent.system.text.clone().map(Kept::Text),
        );
        for block in sent.blocks.iter().chain(&sent.tail) {
            store.refer(block.version, block.text.clone().map(Kept::Text));
        }
        for tool in &sent.tools {
            store.refer(tool.version, tool.tool.clone().map(Kept::Tool));
        }
        let block_ref = |block: &crate::sent::SentBlock| BlockRef {
            source: block.source.clone(),
            version: block.version,
            bytes: block.bytes,
        };
        let blocks: Vec<BlockRef> = sent.blocks.iter().map(block_ref).collect();
        let tools: Vec<ToolRef> = sent
            .tools
            .iter()
            .map(|tool| ToolRef {
                name: tool.name.clone(),
                version: tool.version,
            })
            .collect();
        let before = self.sent.last.as_ref().map(|(refs, ..)| refs);
        let system_changed = before.is_none_or(|before| before.system.0 != sent.system.version);
        let tools_changed = before.is_none_or(|before| *before.tools != *tools);
        let context_changed = before.is_none_or(|before| *before.blocks != *blocks);
        let before_from = before.map(|before| before.from);
        // The lists a request shares with the one before are shared.
        let blocks: Arc<[BlockRef]> = match before {
            Some(before) if !context_changed => before.blocks.clone(),
            _ => blocks.into(),
        };
        let tools: Arc<[ToolRef]> = match before {
            Some(before) if !tools_changed => before.tools.clone(),
            _ => tools.into(),
        };
        let prompt_id = (turn.is_some() && (system_changed || tools_changed || context_changed))
            .then(|| self.next_node());
        let here = SentOrigin {
            turn,
            n,
            node: prompt_id,
        };
        let mut from = [here; 3];
        if let Some(before_from) = before_from {
            for (at, changed) in [system_changed, tools_changed, context_changed]
                .into_iter()
                .enumerate()
            {
                if !changed {
                    from[at] = before_from[at];
                }
            }
        }
        let refs = SentRefs {
            system: (sent.system.version, sent.system.bytes),
            blocks,
            tools,
            tail: sent.tail.iter().map(block_ref).collect(),
            reasoning: sent.reasoning.clone(),
            max_tokens: sent.max_tokens,
            tool_choice: sent.tool_choice,
            from,
        };
        let prompt = prompt_id.map(|id| {
            let before = self.sent.last.as_ref().map(|(refs, ..)| refs.clone());
            let since = self.sent.last.as_ref().map(|(_, turn, n)| (*turn, *n));
            let facts = self.prompt_facts(&refs, before.as_ref(), since, n);
            TakenPrompt {
                id,
                facts,
                refs: refs.clone(),
                before,
            }
        });
        self.sent.store.bound(first_tick);
        self.sent.last = Some((refs.clone(), turn, n));
        Taken { refs, prompt }
    }

    /// What request `n`'s Prompt node says, its pieces `refs` against the
    /// request before's, `before`.
    fn prompt_facts(
        &self,
        refs: &SentRefs,
        before: Option<&SentRefs>,
        since: Option<(Option<usize>, u32)>,
        n: u32,
    ) -> PromptFacts {
        let store = &self.sent.store;
        let system = before.is_none_or(|before| before.system.0 != refs.system.0);
        let tools = before.is_none_or(|before| *before.tools != *refs.tools);
        let context = before.is_none_or(|before| *before.blocks != *refs.blocks);
        let text = store.text(refs.system.0);
        let lines = before.filter(|_| system).and_then(|before| {
            let old = store.text(before.system.0)?;
            Some(
                FileChange {
                    path: String::new(),
                    before: Some(old.to_string()),
                    after: text?.to_string(),
                }
                .line_changes(),
            )
        });
        let (mut added, mut removed, mut changed) = (Vec::new(), Vec::new(), Vec::new());
        let mut blocks_changed = Vec::new();
        if let Some(before) = before {
            added = missing(&refs.tools, &before.tools);
            removed = missing(&before.tools, &refs.tools);
            changed = refs
                .tools
                .iter()
                .filter(|tool| {
                    before
                        .tools
                        .iter()
                        .any(|old| old.name == tool.name && old.version != tool.version)
                })
                .map(|tool| tool.name.to_string())
                .collect();
            for block in refs.blocks.iter() {
                if !before.blocks.iter().any(|old| old == block) {
                    blocks_changed.push(block.source.words().to_string());
                }
            }
            for old in before.blocks.iter() {
                if !refs.blocks.iter().any(|block| block.source == old.source) {
                    blocks_changed.push(old.source.words().to_string());
                }
            }
        }
        PromptFacts {
            n,
            initial: before.is_none(),
            system,
            tools,
            context,
            since,
            system_bytes: refs.system.1,
            system_lines: text.map(|text| text.lines().count()),
            lines,
            offered: refs.tools.len(),
            added,
            removed,
            changed,
            blocks: refs
                .blocks
                .iter()
                .map(|block| block.source.words().to_string())
                .collect(),
            blocks_changed,
            reasoning: present::reasoning_words(refs.reasoning.as_ref()),
            tool_choice: refs.tool_choice,
        }
    }

    /// The Prompt node `id` of turn `turn` (from 0), as its record holds it.
    fn prompt_log(&self, turn: usize, id: NodeId) -> Option<&super::record::PromptLog> {
        self.marks
            .get(turn)?
            .log
            .prompts
            .iter()
            .find(|prompt| prompt.id == id)
    }

    /// What the Prompt node `id` of turn `turn` (from 0) shows on `tab`
    /// (one of [`PageTab::PROMPT`]): the diff against the request before,
    /// the system prompt whole, the tools, or the blocks by who added them.
    /// `None` when the node is not one, or `tab` is not its.
    #[must_use]
    pub fn prompt_page(&self, turn: usize, id: NodeId, tab: PageTab) -> Option<PageRead> {
        let prompt = self.prompt_log(turn, id)?;
        let store = &self.sent.store;
        let refs = &prompt.refs;
        Some(match tab {
            PageTab::Diff => self.prompt_diff(prompt),
            PageTab::SystemPrompt => PageRead::rows(match store.text(refs.system.0) {
                Some(text) => text_rows(text, Tone::Text),
                None => vec![row(present::SENT_NOT_KEPT, Tone::Hint)],
            }),
            PageTab::Tools => tools_read(store, &refs.tools),
            PageTab::Context => {
                PageRead::rows(blocks_rows(store, &refs.blocks, present::NOTHING_IN_SYSTEM))
            }
            PageTab::Reply | PageTab::Thinking | PageTab::Sent => return None,
        })
    }

    /// The Diff of a Prompt node: the system prompt line by line, the tools
    /// by name (one line each) and each changed tool whole, each block that
    /// changed, against the request before.
    fn prompt_diff(&self, prompt: &super::record::PromptLog) -> PageRead {
        let Some(before) = &prompt.before else {
            return PageRead::rows(vec![row(present::NOTHING_BEFORE, Tone::Hint)]);
        };
        let store = &self.sent.store;
        let refs = &prompt.refs;
        let mut sections = Vec::new();
        if before.system.0 != refs.system.0 {
            sections.push(DiffSection::of(
                "System prompt".to_string(),
                store.text(before.system.0).map(ToString::to_string),
                store.text(refs.system.0).map(ToString::to_string),
            ));
        }
        if *before.tools != *refs.tools {
            let line = |tool: &ToolRef| match store.tool(tool.version) {
                Some(kept) => format!("{}  {}", tool.name, crate::first_line(&kept.description)),
                None => tool.name.to_string(),
            };
            // Every line ends: the last tool of one list is never another
            // line for the lack of a newline after it.
            let list = |tools: &[ToolRef]| {
                let mut list = String::new();
                for tool in tools {
                    list.push_str(&line(tool));
                    list.push('\n');
                }
                list
            };
            // A tool whose description or schema alone changed leaves the
            // list as it was: only its own section below says so.
            let (was, now) = (list(&before.tools), list(&refs.tools));
            if was != now {
                sections.push(DiffSection::of("Tools".to_string(), Some(was), Some(now)));
            }
            for tool in refs.tools.iter() {
                let Some(old) = before
                    .tools
                    .iter()
                    .find(|old| old.name == tool.name && old.version != tool.version)
                else {
                    continue;
                };
                sections.push(DiffSection::of(
                    format!("Tool {}", tool.name),
                    store.tool(old.version).map(|kept| kept.text()),
                    store.tool(tool.version).map(|kept| kept.text()),
                ));
            }
        }
        for block in refs.blocks.iter() {
            let old = before.blocks.iter().find(|old| old.source == block.source);
            if old == Some(block) {
                continue;
            }
            let title = format!("Context{}{}", present::FACT_SEPARATOR, block.source.words());
            let after = store.text(block.version).map(ToString::to_string);
            sections.push(match old {
                Some(old) => DiffSection::of(
                    title,
                    store.text(old.version).map(ToString::to_string),
                    after,
                ),
                None => DiffSection::added(title, after),
            });
        }
        for old in before.blocks.iter() {
            if refs.blocks.iter().any(|block| block.source == old.source) {
                continue;
            }
            let title = format!("Context{}{}", present::FACT_SEPARATOR, old.source.words());
            sections.push(DiffSection::of(
                title,
                store.text(old.version).map(ToString::to_string),
                Some(String::new()),
            ));
        }
        PageRead::diff(sections)
    }

    /// The request `n` of turn `turn` (from 0), as its record holds it.
    fn request_refs(&self, turn: usize, n: u32) -> Option<&SentRefs> {
        self.marks
            .get(turn)?
            .log
            .requests
            .iter()
            .rev()
            .find(|request| request.n == n)?
            .sent
            .as_ref()
    }

    /// What request `n` of turn `turn` (from 0) was sent, for its page:
    /// its system prompt, tools and blocks (each changed here, or unchanged
    /// since an earlier request, with the Prompt node that says so), the
    /// blocks at its end with their sizes, and how it asked to be answered.
    /// `None` for a request the run said nothing of.
    #[must_use]
    pub fn sent_with(&self, turn: usize, n: u32) -> Option<SentWith> {
        let refs = self.request_refs(turn, n)?;
        let pieces = [
            (SYSTEM, "System prompt"),
            (TOOLS, "Tools"),
            (CONTEXT, "Context"),
        ]
        .into_iter()
        .map(|(at, name)| {
            let origin = refs.from[at];
            let here = origin.turn == Some(turn) && origin.n == n;
            SentPiece {
                name,
                words: match origin.turn {
                    _ if here => present::CHANGED_HERE.to_string(),
                    Some(was) => present::unchanged_since(was, origin.n),
                    None => format!("unchanged since request {}", origin.n),
                },
                prompt: origin.node.zip(origin.turn),
            }
        })
        .collect();
        let tail = refs
            .tail
            .iter()
            .map(|block| format!("{} {} tokens", block.source.words(), tokens_in(block.bytes)))
            .collect::<Vec<_>>();
        let mut facts = vec![
            Fact::new(
                "Reasoning",
                present::reasoning_words(refs.reasoning.as_ref()),
            ),
            match refs.max_tokens {
                Some(max) => Fact::new("Max tokens", present::tokens(u64::from(max))),
                None => Fact::new("Max tokens", present::NOT_REPORTED).toned(FactTone::Quiet),
            },
            Fact::new("Tool choice", present::tool_choice_words(refs.tool_choice)),
        ];
        facts.push(if tail.is_empty() {
            Fact::new("At its end", "nothing").toned(FactTone::Quiet)
        } else {
            Fact::list("At its end", &tail, "block", "blocks")
        });
        Some(SentWith { pieces, facts })
    }

    /// The blocks request `n` of turn `turn` (from 0) was sent at its end,
    /// each by who added it, whole: its page's [`PageTab::Sent`].
    #[must_use]
    pub fn sent_tail(&self, turn: usize, n: u32) -> Option<PageRead> {
        let refs = self.request_refs(turn, n)?;
        Some(PageRead::rows(blocks_rows(
            &self.sent.store,
            &refs.tail,
            present::NOTHING_AT_END,
        )))
    }

    /// Where the record of what requests were sent stands: it moves with
    /// every request taken (and every version let go), so a view read at one
    /// value is the same until it moves.
    #[must_use]
    pub fn sent_generation(&self) -> u64 {
        self.sent.store.tick
    }

    /// Keep at most `bytes` of what requests were sent (a test's small
    /// bound).
    #[cfg(test)]
    pub(crate) fn set_sent_bound(&mut self, bytes: usize) {
        self.sent.store.bound = bytes;
    }
}

/// A row of a page's text.
fn row(text: impl Into<String>, tone: Tone) -> Row {
    Row {
        text: text.into(),
        tone,
    }
}

/// An estimated count of tokens in `bytes`, in words: `1.2k`.
fn tokens_in(bytes: usize) -> String {
    present::tokens(
        u64::try_from(bytes.div_ceil(model::estimate::BYTES_PER_TOKEN)).unwrap_or(u64::MAX),
    )
}

/// `text` a row a line, in `tone`.
/// A Prompt node's Tools view: each tool its name, then its description
/// and its schema laid out (and a blank row) folded under it; the tools of
/// one MCP server under a heading that names it and counts them, the
/// built-in ones first under `Built in` when any server's are offered.
fn tools_read(store: &SentStore, tools: &[ToolRef]) -> PageRead {
    let names: Vec<String> = tools.iter().map(|tool| tool.name.to_string()).collect();
    let groups = super::list_groups(&names);
    let headed = groups.len() > 1 || groups.iter().any(|group| !group.prefix.is_empty());
    let mut read = PageRead::rows(Vec::new());
    for group in &groups {
        let first = read.folds.len();
        let heading = headed.then(|| {
            read.rows.push(row(
                format!(
                    "{}{}{}",
                    group.label().unwrap_or_else(|| BUILT_IN.to_string()),
                    present::FACT_SEPARATOR,
                    present::count_of(group.rests.len(), "tool", "tools")
                ),
                Tone::Muted,
            ));
            read.rows.len() - 1
        });
        for rest in &group.rests {
            let name = format!("{}{rest}", group.prefix);
            let Some(tool) = tools.iter().find(|tool| *tool.name == *name) else {
                continue;
            };
            let head = read.rows.len();
            read.rows.push(row(name, Tone::Strong));
            let summary = if let Some(kept) = store.tool(tool.version) {
                read.rows.extend(text_rows(&kept.description, Tone::Text));
                let schema = serde_json::to_string_pretty(&kept.parameters).unwrap_or_default();
                read.rows.extend(text_rows(&schema, Tone::Muted));
                crate::first_line(&kept.description).to_string()
            } else {
                read.rows.push(row(present::SENT_NOT_KEPT, Tone::Hint));
                present::SENT_NOT_KEPT.to_string()
            };
            read.rows.push(row("", Tone::Text));
            read.folds.push(RowFold {
                head,
                body: head + 1..read.rows.len(),
                summary,
            });
        }
        if let Some(row) = heading {
            read.groups.push(RowGroup {
                row,
                folds: first..read.folds.len(),
            });
        }
    }
    read
}

/// The heading of the tools no MCP server offers.
const BUILT_IN: &str = "Built in";

fn text_rows(text: &str, tone: Tone) -> Vec<Row> {
    text.split('\n').map(|line| row(line, tone)).collect()
}

/// `blocks` each under who added it and its size, whole; `none` when there
/// are none.
fn blocks_rows(store: &SentStore, blocks: &[BlockRef], none: &str) -> Vec<Row> {
    if blocks.is_empty() {
        return vec![row(none, Tone::Hint)];
    }
    let mut rows = Vec::new();
    for block in blocks {
        if !rows.is_empty() {
            rows.push(row("", Tone::Text));
        }
        rows.push(row(
            format!(
                "{}{}{} tokens",
                block.source.words(),
                present::FACT_SEPARATOR,
                tokens_in(block.bytes)
            ),
            Tone::Strong,
        ));
        match store.text(block.version) {
            Some(text) => rows.extend(text_rows(text, Tone::Text)),
            None => rows.push(row(present::SENT_NOT_KEPT, Tone::Hint)),
        }
    }
    rows
}

/// The views of a page that has more than one: a Prompt node's four, a
/// request's two. Search and copy act on the one shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PageTab {
    /// A Prompt node: what changed since the request before.
    Diff,
    /// A Prompt node: the system prompt, whole.
    SystemPrompt,
    /// A Prompt node: each tool, its description and its schema.
    Tools,
    /// A Prompt node: the blocks added to the system prompt, by who added
    /// them.
    Context,
    /// A request: its reply (its text, or the calls it made).
    Reply,
    /// A request: what it thought, whole.
    Thinking,
    /// A request: the blocks added at its end, by who added them.
    Sent,
}

impl PageTab {
    /// A Prompt node's views, in order.
    pub const PROMPT: [Self; 4] = [Self::Diff, Self::SystemPrompt, Self::Tools, Self::Context];
    /// A request's views, in order, when it thought and says what it was
    /// sent.
    pub const REQUEST: [Self; 3] = [Self::Reply, Self::Thinking, Self::Sent];

    /// A request's views: Reply, then Thinking when it `thought` (with
    /// words), then Context for this request when it says what it was
    /// `sent`; none when Reply would be alone.
    #[must_use]
    pub const fn request(thought: bool, sent: bool) -> &'static [Self] {
        match (thought, sent) {
            (true, true) => &Self::REQUEST,
            (true, false) => &[Self::Reply, Self::Thinking],
            (false, true) => &[Self::Reply, Self::Sent],
            (false, false) => &[],
        }
    }

    /// The view's name on its tab.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Diff => "Diff",
            Self::SystemPrompt => "System prompt",
            Self::Tools => "Tools",
            Self::Context => "Context",
            Self::Reply => "Reply",
            Self::Thinking => "Thinking",
            Self::Sent => "Context for this request",
        }
    }
}

/// One part of a Prompt node's Diff: what it is of, and the change, or why
/// there is none to show (a version not kept).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffSection {
    pub title: String,
    /// The text before and after; `before` is `None` for a block added.
    pub change: Option<FileChange>,
    /// Why there is no change to show.
    pub note: Option<&'static str>,
}

impl DiffSection {
    fn of(title: String, before: Option<String>, after: Option<String>) -> Self {
        match (before, after) {
            (Some(before), Some(after)) => Self::changed(title, Some(before), after),
            _ => Self::gone(title),
        }
    }

    fn added(title: String, after: Option<String>) -> Self {
        match after {
            Some(after) => Self::changed(title, None, after),
            None => Self::gone(title),
        }
    }

    fn changed(title: String, before: Option<String>, after: String) -> Self {
        Self {
            change: Some(FileChange {
                path: title.clone(),
                before,
                after,
            }),
            title,
            note: None,
        }
    }

    fn gone(title: String) -> Self {
        Self {
            title,
            change: None,
            note: Some(present::SENT_NOT_KEPT),
        }
    }

    /// Its rows as search and copy read them: its title, then the change's
    /// lines (as a step's diff gives them) or the note.
    #[must_use]
    pub fn rows(&self) -> Vec<Row> {
        let mut rows = vec![row(self.title.clone(), Tone::Strong)];
        match (&self.change, self.note) {
            (Some(change), _) => rows.extend(Content::Diff(change.clone()).lines()),
            (None, Some(note)) => rows.push(row(note, Tone::Hint)),
            (None, None) => {}
        }
        rows
    }
}

/// A view of a page, read: its rows as search and copy read them, and its
/// diff when it is one (its rows are then the diff's, section by section).
/// A Tools view also says how its rows fold: a tool a fold, under the
/// heading of its server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRead {
    pub rows: Vec<Row>,
    pub diff: Vec<DiffSection>,
    pub folds: Vec<RowFold>,
    pub groups: Vec<RowGroup>,
}

/// Rows that fold under the row that heads them (a tool under its name):
/// folded, the head alone is drawn, with `summary` beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowFold {
    pub head: usize,
    /// The rows it hides, right after its head.
    pub body: std::ops::Range<usize>,
    /// What the head says while folded: the first line of its description.
    pub summary: String,
}

/// A row that heads a group of folds (the tools of one server): `folds`
/// are their indices in [`PageRead::folds`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowGroup {
    pub row: usize,
    pub folds: std::ops::Range<usize>,
}

impl PageRead {
    fn rows(rows: Vec<Row>) -> Self {
        Self {
            rows,
            diff: Vec::new(),
            folds: Vec::new(),
            groups: Vec::new(),
        }
    }

    fn diff(sections: Vec<DiffSection>) -> Self {
        Self {
            rows: sections.iter().flat_map(DiffSection::rows).collect(),
            diff: sections,
            folds: Vec::new(),
            groups: Vec::new(),
        }
    }

    /// The fold whose head or body holds `row`, by its index.
    #[must_use]
    pub fn fold_of(&self, row: usize) -> Option<usize> {
        self.folds
            .iter()
            .position(|fold| fold.head == row || fold.body.contains(&row))
    }
}

/// A piece of what a request was sent, for its page: its name, whether it
/// changed with this request or since when it is unchanged, and the Prompt
/// node that says it changed (its turn, from 0, and id).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentPiece {
    pub name: &'static str,
    pub words: String,
    pub prompt: Option<(NodeId, usize)>,
}

/// What a request was sent, for its page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentWith {
    /// Its system prompt, its tools, its blocks.
    pub pieces: Vec<SentPiece>,
    /// Its reasoning, its max tokens, its tool choice, what was added at its
    /// end.
    pub facts: Vec<Fact>,
}
