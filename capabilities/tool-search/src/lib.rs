//! `capability-tool-search` — deferred-tool loading.
//!
//! A small core toolset (`read`/`write`/`edit`/`bash`/`text_search` + this
//! crate's own `search_tools`) is advertised every request. Every other tool is
//! marked `deferred` (via `#[tool(... deferred)]` → [`model::ToolDef::deferred`])
//! and withheld, so the tool block the model sees — and pays tokens for — stays
//! small as the tool count grows (MCP, niche tools).
//!
//! This capability does two things, both in
//! [`RequestHooks::before_request`](capabilities_core::RequestHooks::before_request):
//! it **filters** the per-request tool list down to the non-deferred tools plus
//! any the model has activated, and appends a short **discovery note** naming
//! the still-hidden tools (name and one-liner only) so the model knows they
//! exist — a deferred tool it can't see is one it never loads.
//!
//! It also contributes the always-on **`search_tools`** meta-tool: given a
//! query it matches the hidden tools and ACTIVATES the best few matches, so the
//! next request advertises their full schema and the model can call them; the
//! other matches are named in its answer ([`find`] is the matching). A query
//! with no word to match (empty, missing, or only words under three characters)
//! or one that matches nothing loads nothing: every tool loaded stays in every
//! later request, so the cheapest call must not be the one that loads the most.
//! It names the tools that can be loaded instead.
//!
//! A model that skips `search_tools` and calls a hidden tool by name still gets
//! its result, and the call loads the tool
//! ([`ToolResultHooks::after_tool`](capabilities_core::ToolResultHooks::after_tool)).
//! A tool marked [`ToolDef::unlisted`] (a capability with nothing configured)
//! is left out of the note and out of every worded search; its exact name still
//! loads it, and so does a call by name.
//!
//! Deferred ≠ unregistered: every tool's handler stays registered and
//! dispatchable. Deferral controls only *advertisement*; activation lives in the
//! per-session state the bundle keys by session id, so loading tools in one
//! conversation cannot leak into another.

use std::collections::HashSet;
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{
    Capability, CapabilityContext, Hooks, RequestEdit, RequestHooks, ToolResponse, ToolResultHooks,
};
use model::{Tool, ToolDef};
use serde::{Deserialize, Serialize};
use tool_macro::{tool, ToolArgs, ToolResult};

// ── Session live state ────────────────────────────────────────────────────

const STATE_OWNER: &str = "tool-search";
const ACTIVE_KEY: &str = "active";
const CATALOG_KEY: &str = "catalog";

/// Names of deferred tools the model has activated this session. Starts empty;
/// `search_tools` inserts matches; `before_request` keeps these advertised.
fn active_set(ctx: &CapabilityContext) -> Arc<RwLock<HashSet<String>>> {
    ctx.session.state.get_or_insert_with(
        STATE_OWNER,
        ACTIVE_KEY,
        RwLock::<HashSet<String>>::default,
    )
}

/// Catalog of currently-hidden deferred tools, snapshotted each request by
/// `before_request` from the full tool list — so the `search_tools` handler,
/// which never sees the tool list, has something to search.
fn catalog(ctx: &CapabilityContext) -> Arc<RwLock<Vec<CatalogEntry>>> {
    ctx.session.state.get_or_insert_with(
        STATE_OWNER,
        CATALOG_KEY,
        RwLock::<Vec<CatalogEntry>>::default,
    )
}

#[derive(Clone)]
struct CatalogEntry {
    name: String,
    /// The tool's full description (matched against for search); the discovery
    /// note shows only a shortened form via [`short_desc`].
    description: String,
    /// Whether the discovery note names the tool; an unlisted one is found
    /// only by its exact name (see [`ToolDef::unlisted`]).
    listed: bool,
    /// The note line it shares with its capability's other hidden tools
    /// ([`ToolDef::group`]); `None` for a line of its own.
    group: Option<&'static str>,
}

// ── Capability ────────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct ToolSearchCapability;

/// The name this capability registers under: what its
/// [`capabilities_core::Capability::name`] returns.
pub const ID: &str = "tool-search";

#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(ToolSearchCapability)
}

impl Capability for ToolSearchCapability {
    fn name(&self) -> &'static str {
        ID
    }

    fn description(&self) -> &'static str {
        "Loads tools when the model needs them"
    }

    fn display_name(&self) -> &'static str {
        "tool search"
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        vec![self.search_tools_tool()]
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            request: Some(self),
            results: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait]
impl ToolResultHooks for ToolSearchCapability {
    /// A model that calls a deferred tool by name, without `search_tools`
    /// first, still gets the result (dispatch only needs the handler); the
    /// call also loads the tool, so the next request advertises its schema
    /// and the note stops naming it. A weak model never has to plan the
    /// two-step hop.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    async fn after_tool(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        _args: &serde_json::Value,
        _result: &mut String,
    ) {
        let hidden = catalog(ctx)
            .read()
            .recover_poisoned()
            .iter()
            .any(|e| e.name == name);
        if hidden {
            active_set(ctx)
                .write()
                .recover_poisoned()
                .insert(name.to_string());
        }
    }
}

#[async_trait]
impl RequestHooks for ToolSearchCapability {
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    async fn before_request(&self, ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        // `edit.tool_defs` starts as the FULL set each request. Snapshot the
        // hidden (deferred, not-yet-activated) tools BEFORE filtering so the
        // catalog and the discovery note see them.
        let active = active_set(ctx).read().recover_poisoned().clone();
        let hidden: Vec<CatalogEntry> = edit
            .tool_defs
            .iter()
            .filter(|t| t.deferred && !active.contains(&t.name))
            .map(|t| CatalogEntry {
                name: t.name.clone(),
                description: t.description.clone(),
                listed: !t.unlisted,
                group: t.group,
            })
            .collect();

        // Publish the catalog for the `search_tools` handler (overwrite per
        // turn). Dry-run request previews need the filtered tools and discovery
        // note, but must not replace the live catalog used by the agent.
        if !ctx.run.dry_run {
            catalog(ctx).write().recover_poisoned().clone_from(&hidden);
        }

        // Surface the hidden tools to the model (names + one-liners only).
        if let Some(note) = discovery_note(&hidden) {
            if !edit.system_suffix.is_empty() {
                edit.system_suffix.push_str("\n\n");
            }
            edit.system_suffix.push_str(&note);
        }

        // Keep non-deferred tools + activated ones (`search_tools` is itself
        // non-deferred, so it always survives).
        retain_advertised(edit.tool_defs, &active);
    }
}

// ── `search_tools` meta-tool ──────────────────────────────────────────────

/// Arguments for `search_tools`.
#[derive(Debug, Clone, Serialize, Deserialize, ToolArgs)]
struct SearchToolsArgs {
    #[field(description = "Words for what you need to do, such as \"fetch a web page\".")]
    query: Option<String>,
}

/// A tool that `search_tools` just loaded.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(description = "A tool that `search_tools` just loaded.")]
struct LoadedTool {
    #[field(description = "The tool's name — call it directly on your next step.")]
    name: String,
    #[field(description = "What the tool does.")]
    description: String,
}

/// Typed payload: the tools now loaded and callable.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(description = "Typed payload: the tools now loaded and callable.")]
struct SearchToolsData {
    #[field(description = "Tools now loaded and callable on your next step.")]
    loaded: Vec<LoadedTool>,
    #[field(
        description = "Tools that can be loaded and were not: matches past the most one search loads or far weaker than the best, best first, or every tool that can be loaded when `query` had no word to match or matched nothing; at most 40, and the summary counts the rest. Call one by name and it loads, or search with words that name it; absent when every match loaded."
    )]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    not_loaded: Vec<String>,
}

/// The most tools one worded search loads. A query that names a plugin or a
/// server matches every tool it has (a browser server has thirty), and each
/// tool loaded stays in every later request with its whole schema: a long list
/// costs tokens on every turn and a weak model picks from it poorly. The best
/// matches load (those scoring more than half of the best one, see [`find`])
/// and the rest are named.
const MAX_LOADED_PER_SEARCH: usize = 8;

/// The most tool names `not_loaded` holds, in every answer: with a hundred
/// tools hidden the whole list would pass the offload threshold and be spilled
/// to a file. The answer says how many are left out.
const MAX_NAMED: usize = 40;

/// `names` cut to [`MAX_NAMED`], and how many were left out.
fn capped_names(mut names: Vec<String>) -> (Vec<String>, usize) {
    let left_out = names.len().saturating_sub(MAX_NAMED);
    names.truncate(MAX_NAMED);
    (names, left_out)
}

/// The answer when no tool is left to load.
const NOTHING_TO_LOAD: &str = "No additional tools to load — everything is already available.";

/// The most bytes of a query a summary quotes: the summary is cut at
/// `MAX_SUMMARY_BYTES`, and what to do next comes after the query.
const MAX_QUOTED_QUERY: usize = 40;

impl ToolSearchCapability {
    #[tool(
        name = "search_tools",
        verb = "Load",
        target = "tools[: {query}]",
        description = "Load more tools by what you need to do. The tools whose name or description has a word of `query` become callable; with no `query` it lists their names and loads none.",
        read_only
    )]
    #[tracing::instrument(name = "tool.search_tools", skip_all, fields(tool.query = %args.query.as_deref().unwrap_or_default()))]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    async fn search_tools(
        &self,
        ctx: CapabilityContext,
        args: SearchToolsArgs,
    ) -> Result<ToolResponse<SearchToolsData>, String> {
        let cat = catalog(&ctx).read().recover_poisoned().clone();
        if cat.is_empty() {
            return Ok(ToolResponse::ok(
                NOTHING_TO_LOAD,
                SearchToolsData {
                    loaded: vec![],
                    not_loaded: vec![],
                },
            ));
        }

        let query = args.query.as_deref().unwrap_or_default().trim();
        let found = find(&cat, query);
        if found.loaded.is_empty() {
            // Nothing loads, and the answer is not a dead end: it names what
            // can be loaded. An unlisted tool stays out, as it does of the note.
            let (names, left_out) = capped_names(
                cat.iter()
                    .filter(|e| e.listed)
                    .map(|e| e.name.clone())
                    .collect(),
            );
            // With none listed (only unlisted tools are hidden) there is
            // nothing to name, but a call by a tool's name still runs it.
            let and_more = if left_out == 0 {
                String::new()
            } else {
                format!(" (and {left_out} more)")
            };
            let summary = match (no_words(query), names.is_empty()) {
                (Some(NoWords::Empty), false) => format!(
                    "Nothing loaded. Call one of the tools in `not_loaded`{and_more} by its \
                     name, or search with words for what you need."
                ),
                (Some(NoWords::Empty), true) => "Nothing loaded, and no tool can be listed. A \
                                                 tool can still be called by its name."
                    .to_string(),
                (Some(NoWords::TooShort), false) => format!(
                    "Nothing loaded: a word needs 3 or more letters. Call one of the tools in \
                     `not_loaded`{and_more} by its name, or search with longer words."
                ),
                (Some(NoWords::TooShort), true) => "Nothing loaded: a word needs 3 or more \
                                                    letters. No tool can be listed; a tool can \
                                                    still be called by its name."
                    .to_string(),
                (None, false) => format!(
                    "No tool matched \"{}\", and nothing loaded. Call one of the tools in \
                     `not_loaded`{and_more} by its name, or search with other words.",
                    shown_query(query)
                ),
                (None, true) => format!(
                    "No tool matched \"{}\", and nothing loaded. No tool can be listed; a tool \
                     can still be called by its name.",
                    shown_query(query)
                ),
            };
            return Ok(ToolResponse::ok(
                summary,
                SearchToolsData {
                    loaded: vec![],
                    not_loaded: names,
                },
            ));
        }
        // The best matches load; those past the cap, and those that matched far
        // less than the best, are named, best first.
        let matches = found.loaded;
        let matched_too = found.named.len();
        let (not_loaded, left_out) =
            capped_names(found.named.into_iter().map(|e| e.name).collect());

        // Activate the matches so the next request advertises their schema.
        {
            let active = active_set(&ctx);
            let mut act = active.write().recover_poisoned();
            for e in &matches {
                act.insert(e.name.clone());
            }
        }

        let loaded: Vec<LoadedTool> = matches
            .iter()
            .map(|e| LoadedTool {
                name: e.name.clone(),
                description: e.description.clone(),
            })
            .collect();
        // The names are in `data.loaded`, and a summary is cut at
        // `MAX_SUMMARY_BYTES`: it says how many loaded and how many more matched.
        let more = if matched_too == 0 {
            String::new()
        } else if left_out == 0 {
            format!(" {matched_too} more matched and are named under `not_loaded`.")
        } else {
            format!(
                " {matched_too} more matched; `not_loaded` names the first {} (and {left_out} \
                 more).",
                not_loaded.len()
            )
        };
        Ok(ToolResponse::ok(
            format!("Loaded {} tool(s), callable now.{more}", loaded.len()),
            SearchToolsData { loaded, not_loaded },
        ))
    }
}

// ── Pure helpers (unit-tested without the globals) ────────────────────────

/// Keep non-deferred tools plus any activated deferred tools; drop the rest.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn retain_advertised(defs: &mut Vec<ToolDef>, active: &HashSet<String>) {
    defs.retain(|t| !t.deferred || active.contains(&t.name));
}

/// First sentence (or first ~100 chars) of a tool description — what the
/// discovery note shows so listing hidden tools stays cheap (the bulky part is
/// the parameter schema, which stays deferred until the tool is loaded).
/// Public so that a test of every tool's description reads the first sentence
/// as the note does and not through a copy of this rule.
#[must_use]
pub fn short_desc(desc: &str) -> String {
    let first = desc.split(". ").next().unwrap_or(desc).trim();
    let first = first.strip_suffix('.').unwrap_or(first);
    const CAP: usize = 100;
    if first.chars().count() <= CAP {
        first.to_string()
    } else {
        // Cut at a word, not in the middle of one.
        let head: String = first.chars().take(CAP).collect();
        let ends_a_word = first[head.len()..].starts_with(char::is_whitespace);
        let at_word = match head.rfind(char::is_whitespace) {
            Some(at) if !ends_a_word => &head[..at],
            _ => head.as_str(),
        };
        format!("{}…", at_word.trim_end())
    }
}

/// The system-prompt note listing hidden tools by name + one-liner, or `None`
/// when nothing is hidden. Tools of one group ([`ToolDef::group`]) share one
/// line, `- a, b, c: what they do`, where the first of them would stand; every
/// other tool has a line of its own, `- name: its first sentence`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn discovery_note(hidden: &[CatalogEntry]) -> Option<String> {
    let hidden: Vec<&CatalogEntry> = hidden.iter().filter(|e| e.listed).collect();
    if hidden.is_empty() {
        return None;
    }
    // Each line: the names on it, and what it says of them.
    let mut lines: Vec<(Vec<&str>, String)> = Vec::new();
    let mut group_line: Vec<(&'static str, usize)> = Vec::new();
    for e in hidden {
        let Some(group) = e.group else {
            lines.push((vec![e.name.as_str()], short_desc(&e.description)));
            continue;
        };
        if let Some(&(_, at)) = group_line.iter().find(|(name, _)| *name == group) {
            lines[at].0.push(e.name.as_str());
        } else {
            group_line.push((group, lines.len()));
            lines.push((vec![e.name.as_str()], group.to_string()));
        }
    }
    let mut s = String::from(
        "More tools, not loaded yet: call one by name and it loads, or load several with \
         `search_tools`:\n",
    );
    for (names, says) in lines {
        s.push_str("- ");
        s.push_str(&names.join(", "));
        s.push_str(": ");
        s.push_str(&says);
        s.push('\n');
    }
    Some(s)
}

/// The tokens of a text: its lowercase runs of letters and digits. With `camel`
/// a lowercase letter followed by an uppercase one also ends a run, so
/// `takeScreenshot` is `take` and `screenshot`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn tokens(text: &str, camel: bool) -> Vec<String> {
    let mut found = Vec::new();
    let mut run = String::new();
    let mut after_lower = false;
    for c in text.chars() {
        if !c.is_alphanumeric() {
            if !run.is_empty() {
                found.push(std::mem::take(&mut run));
            }
            after_lower = false;
            continue;
        }
        if camel && c.is_uppercase() && after_lower && !run.is_empty() {
            found.push(std::mem::take(&mut run));
        }
        run.extend(c.to_lowercase());
        after_lower = c.is_lowercase();
    }
    if !run.is_empty() {
        found.push(run);
    }
    found
}

/// The most words of a query that are used: the first distinct ones. The rest
/// are ignored, so a pasted file as the `query` costs no more than a sentence.
const MAX_QUERY_WORDS: usize = 16;

/// The words of a query: its tokens (a query is not split at camelCase, so
/// `GitHub` is `github`) of at least 3 characters, each once, the first
/// [`MAX_QUERY_WORDS`].
fn query_words(query: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for word in tokens(query, false) {
        if word.chars().count() >= 3 && !words.contains(&word) {
            words.push(word);
            if words.len() == MAX_QUERY_WORDS {
                break;
            }
        }
    }
    words
}

/// Why a query has no word to search with, when it has none.
enum NoWords {
    /// Nothing to search for: empty, blank, or no letter or digit in it.
    Empty,
    /// Words, all shorter than 3 characters.
    TooShort,
}

fn no_words(query: &str) -> Option<NoWords> {
    if !query_words(query).is_empty() {
        None
    } else if tokens(query, false).is_empty() {
        Some(NoWords::Empty)
    } else {
        Some(NoWords::TooShort)
    }
}

/// A query as a summary quotes it: at most `MAX_QUOTED_QUERY` bytes, cut at a
/// character.
fn shown_query(query: &str) -> String {
    if query.len() <= MAX_QUOTED_QUERY {
        return query.to_string();
    }
    let mut end = MAX_QUOTED_QUERY;
    while !query.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &query[..end])
}

/// A hidden tool with the tokens a query is matched against.
struct Tokenized<'a> {
    entry: &'a CatalogEntry,
    /// The name's tokens, camelCase split: `mcp__chrome__list_pages` is `mcp`,
    /// `chrome`, `list`, `pages`.
    name: Vec<String>,
    /// The description's tokens.
    description: Vec<String>,
}

/// Whether a query word matches a token: equal once one trailing `s` is
/// dropped from each (`page`, `pages`), or, for a word of 4 or more characters,
/// a prefix of the token (`screen` is `screenshot`). Nothing else: no substring
/// of a token matches, so `use` is not in `use_skill`'s `skill` nor `web` in
/// `webp`.
fn word_matches(word: &str, token: &str) -> bool {
    let singular = |text: &'_ str| text.strip_suffix('s').unwrap_or(text).to_string();
    singular(word) == singular(token) || (word.chars().count() >= 4 && token.starts_with(word))
}

fn matches_any(word: &str, tokens: &[String]) -> bool {
    tokens.iter().any(|token| word_matches(word, token))
}

/// What a search found: the tools it loads, and the others that scored.
struct Found {
    loaded: Vec<CatalogEntry>,
    named: Vec<CatalogEntry>,
}

/// Search the hidden-tool catalog for a query.
///
/// An unlisted tool ([`ToolDef::unlisted`]) can only report that its capability
/// has nothing configured, so a worded search is not for it: it takes no part
/// in rules 1, 3 and 4 (no name or description tokens, and it is not counted in
/// the catalog's size), and only rule 2 loads it.
///
/// 1. Tokens: a name's are the lowercase runs of letters and digits of it, with
///    camelCase split; a description's the runs of it. A query's words are its
///    lowercase runs (not split at camelCase), those under 3 characters
///    dropped, the first [`MAX_QUERY_WORDS`] distinct ones kept. A word matches
///    a token by [`word_matches`], and nothing else matches, in a name either.
/// 2. An exact name wins: a query that, trimmed of whitespace and backticks, is
///    the name of a hidden tool, unlisted or not, loads that tool and nothing
///    else.
/// 3. A word is common when it matches (a name or a description token of) more
///    than half of the catalog; with fewer than two tools none is. A common
///    word such as "the" or "use" would otherwise reach nearly every tool, and
///    each tool loaded stays in every later request.
/// 4. A tool scores 2 for each word that matches one of its name tokens, else 1
///    for each that matches one of its description tokens. Only the words that
///    are not common count; if no tool scores, the common words count again, by
///    name tokens only (so a server's name alone still finds its tools).
/// 5. The tools whose score is more than half of the best load, best first, at
///    most [`MAX_LOADED_PER_SEARCH`]. Every other tool that scored is named.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn find(cat: &[CatalogEntry], query: &str) -> Found {
    let exact = query.trim_matches(|c: char| c.is_whitespace() || c == '`');
    if let Some(entry) = cat.iter().find(|e| e.name == exact) {
        return Found {
            loaded: vec![entry.clone()],
            named: Vec::new(),
        };
    }
    let words = query_words(query);
    // An unlisted tool takes no part in word matching, nor in the catalog's size.
    let tools: Vec<Tokenized> = cat
        .iter()
        .filter(|entry| entry.listed)
        .map(|entry| Tokenized {
            entry,
            name: tokens(&entry.name, true),
            description: tokens(&entry.description, false),
        })
        .collect();
    let is_common = |word: &str| {
        tools.len() >= 2
            && tools
                .iter()
                .filter(|t| matches_any(word, &t.name) || matches_any(word, &t.description))
                .count()
                * 2
                > tools.len()
    };
    let (common, plain): (Vec<&String>, Vec<&String>) = words.iter().partition(|w| is_common(w));

    let score = |tool: &Tokenized, words: &[&String], names_only: bool| -> usize {
        words
            .iter()
            .map(|word| {
                if matches_any(word, &tool.name) {
                    2
                } else {
                    usize::from(!names_only && matches_any(word, &tool.description))
                }
            })
            .sum()
    };
    let rank = |words: &[&String], names_only: bool| -> Vec<(usize, &CatalogEntry)> {
        let mut scored: Vec<(usize, &CatalogEntry)> = tools
            .iter()
            .map(|tool| (score(tool, words, names_only), tool.entry))
            .filter(|(score, _)| *score > 0)
            .collect();
        // Stable: equal scores keep the catalog's order.
        scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        scored
    };
    let mut scored = rank(&plain, false);
    if scored.is_empty() {
        scored = rank(&common, true);
    }

    let best = scored.first().map_or(0, |(score, _)| *score);
    let strong = scored
        .iter()
        .take_while(|(score, _)| score * 2 > best)
        .count()
        .min(MAX_LOADED_PER_SEARCH);
    let named = scored.split_off(strong);
    Found {
        loaded: scored.into_iter().map(|(_, e)| e.clone()).collect(),
        named: named.into_iter().map(|(_, e)| e.clone()).collect(),
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod golden_schemas;
#[cfg(test)]
mod tests;
