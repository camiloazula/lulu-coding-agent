//! `capability-tool-search` — deferred-tool loading.
//!
//! A small core toolset (`read`/`write`/`edit`/`bash`/`text_search` + this
//! crate's own `search_tools`) is advertised every request. Every other tool is
//! marked `deferred` (via `#[tool(... deferred)]` → [`model::ToolDef::deferred`])
//! and withheld, so the tool block the model sees — and pays tokens for — stays
//! small as the tool count grows (MCP, niche tools).
//!
//! This capability does two things, both in [`Capability::before_request`]: it
//! **filters** the per-request tool list down to the non-deferred tools plus any
//! the model has activated, and appends a short **discovery note** naming the
//! still-hidden tools (name and one-liner only) so the model knows they exist —
//! a deferred tool it can't see is one it never loads.
//!
//! It also contributes the always-on **`search_tools`** meta-tool: given a
//! query it matches the hidden tools and ACTIVATES the best few matches (all of
//! them for an empty query), so the next request advertises their full schema
//! and the model can call them; the other matches are named in its answer.
//!
//! A model that skips `search_tools` and calls a hidden tool by name still gets
//! its result, and the call loads the tool ([`Capability::after_tool`]). A tool
//! marked [`ToolDef::unlisted`] (a capability with nothing configured) is left
//! out of the note but stays searchable and loadable.
//!
//! Deferred ≠ unregistered: every tool's handler stays registered and
//! dispatchable. Deferral controls only *advertisement*; activation lives in the
//! per-session state the bundle keys by session id, so loading tools in one
//! conversation cannot leak into another.

use std::collections::HashSet;
use std::sync::{Arc, PoisonError, RwLock};

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, RequestEdit, ToolResponse};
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
    ctx.session_state.get_or_insert_with(
        STATE_OWNER,
        ACTIVE_KEY,
        RwLock::<HashSet<String>>::default,
    )
}

/// Catalog of currently-hidden deferred tools, snapshotted each request by
/// `before_request` from the full tool list — so the `search_tools` handler,
/// which never sees the tool list, has something to search.
fn catalog(ctx: &CapabilityContext) -> Arc<RwLock<Vec<CatalogEntry>>> {
    ctx.session_state.get_or_insert_with(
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
    /// Whether the discovery note names the tool; an unlisted one stays
    /// searchable and loadable (see [`ToolDef::unlisted`]).
    listed: bool,
    /// The note line it shares with its capability's other hidden tools
    /// ([`ToolDef::group`]); `None` for a line of its own.
    group: Option<&'static str>,
}

// ── Capability ────────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct ToolSearchCapability;

#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(ToolSearchCapability)
}

#[async_trait]
impl Capability for ToolSearchCapability {
    fn name(&self) -> &'static str {
        "tool-search"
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

    async fn before_request(&self, ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        // `edit.tool_defs` starts as the FULL set each request. Snapshot the
        // hidden (deferred, not-yet-activated) tools BEFORE filtering so the
        // catalog and the discovery note see them.
        let active = active_set(ctx)
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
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
        if !ctx.dry_run {
            catalog(ctx)
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .clone_from(&hidden);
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

    /// A model that calls a deferred tool by name, without `search_tools`
    /// first, still gets the result (dispatch only needs the handler); the
    /// call also loads the tool, so the next request advertises its schema
    /// and the note stops naming it. A weak model never has to plan the
    /// two-step hop.
    async fn after_tool(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        _args: &serde_json::Value,
        _result: &mut String,
    ) {
        let hidden = catalog(ctx)
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|e| e.name == name);
        if hidden {
            active_set(ctx)
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(name.to_string());
        }
    }
}

// ── `search_tools` meta-tool ──────────────────────────────────────────────

/// Arguments for `search_tools`.
#[derive(Debug, Clone, Serialize, Deserialize, ToolArgs)]
struct SearchToolsArgs {
    #[field(description = "What you need to do, in a few words (e.g. \"fetch a web page\").")]
    #[serde(default)]
    query: String,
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
        description = "Tools that matched too, past the most one search loads, best first. Call one by name and it loads, or search with words that name it; absent when every match loaded."
    )]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    not_loaded: Vec<String>,
}

/// The most tools one worded search loads. A query that names a plugin or a
/// server matches every tool it has (a browser server has thirty), and each
/// tool loaded stays in every later request with its whole schema: a long list
/// costs tokens on every turn and a weak model picks from it poorly. The best
/// matches load and the rest are named. An empty query still loads them all.
const MAX_LOADED_PER_SEARCH: usize = 8;

impl ToolSearchCapability {
    #[tool(
        name = "search_tools",
        verb = "Load",
        target = "tools[: {query}]",
        description = "Load tools that are not loaded yet: the ones whose name or description has a word of the query. Leave it empty to load them all.",
        read_only
    )]
    #[tracing::instrument(name = "tool.search_tools", skip_all, fields(tool.query = %args.query))]
    async fn search_tools(
        &self,
        ctx: CapabilityContext,
        args: SearchToolsArgs,
    ) -> Result<ToolResponse<SearchToolsData>, String> {
        let cat = catalog(&ctx)
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if cat.is_empty() {
            return Ok(ToolResponse::ok(
                "No additional tools to load — everything is already available.",
                SearchToolsData {
                    loaded: vec![],
                    not_loaded: vec![],
                },
            ));
        }

        let mut matches = search_catalog(&cat, &args.query);
        let not_loaded: Vec<String> = if args.query.trim().is_empty() {
            Vec::new()
        } else {
            matches
                .split_off(MAX_LOADED_PER_SEARCH.min(matches.len()))
                .into_iter()
                .map(|e| e.name)
                .collect()
        };
        if matches.is_empty() {
            let names = cat
                .iter()
                .map(|e| e.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return Ok(ToolResponse::ok(
                format!(
                    "No loadable tool matched \"{}\". Available: {names}.",
                    args.query
                ),
                SearchToolsData {
                    loaded: vec![],
                    not_loaded: vec![],
                },
            ));
        }

        // Activate the matches so the next request advertises their schema.
        {
            let active = active_set(&ctx);
            let mut act = active.write().unwrap_or_else(PoisonError::into_inner);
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
        let names = loaded
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        // The summary is cut short, so what did not load is said first.
        let more = if not_loaded.is_empty() {
            String::new()
        } else {
            format!(
                " ({} more matched and are named under `not_loaded`)",
                not_loaded.len()
            )
        };
        Ok(ToolResponse::ok(
            format!(
                "Loaded {} tool(s){more}: {names}. Call them directly now.",
                loaded.len()
            ),
            SearchToolsData { loaded, not_loaded },
        ))
    }
}

// ── Pure helpers (unit-tested without the globals) ────────────────────────

/// Keep non-deferred tools plus any activated deferred tools; drop the rest.
fn retain_advertised(defs: &mut Vec<ToolDef>, active: &HashSet<String>) {
    defs.retain(|t| !t.deferred || active.contains(&t.name));
}

/// First sentence (or first ~100 chars) of a tool description — what the
/// discovery note shows so listing hidden tools stays cheap (the bulky part is
/// the parameter schema, which stays deferred until the tool is loaded).
fn short_desc(desc: &str) -> String {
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

/// Match a query against the hidden-tool catalog. An empty query loads
/// everything; otherwise a tool matches when any significant query word (≥3
/// chars) is a case-insensitive substring of its name or description, with
/// `-`, `_` and `/` between words counting as the same separator. The best
/// matches come first: a word found in the name counts twice one found only
/// in the description; equal ones keep the catalog's order.
fn search_catalog(cat: &[CatalogEntry], query: &str) -> Vec<CatalogEntry> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return cat.to_vec();
    }
    let words: Vec<String> = q
        .split_whitespace()
        .filter(|w| w.chars().count() >= 3)
        .map(str::to_string)
        .collect();
    if words.is_empty() {
        return Vec::new();
    }
    let spelled: Vec<String> = words.iter().map(|w| spaced(w)).collect();
    let found_in = |text: &str, word: &str, spelled: &str| {
        let text = text.to_lowercase();
        text.contains(word) || spaced(&text).contains(spelled)
    };
    let mut scored: Vec<(usize, &CatalogEntry)> = cat
        .iter()
        .filter_map(|e| {
            let all = format!("{} {}", e.name, e.description);
            // A word in the name is in the whole text too: it counts twice.
            let score: usize = words
                .iter()
                .zip(&spelled)
                .map(|(w, sp)| {
                    usize::from(found_in(&e.name, w, sp)) + usize::from(found_in(&all, w, sp))
                })
                .sum();
            (score > 0).then_some((score, e))
        })
        .collect();
    // Stable: equal scores keep the catalog's order.
    scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    scored.into_iter().map(|(_, e)| e.clone()).collect()
}

/// `text` with every run of characters that are not letters or digits made one
/// space, so `lulu-chrome/chrome` and `lulu_chrome_chrome` read the same: a
/// plugin's server id is joined into its tools' names by such characters.
fn spaced(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

// ── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod golden_schemas;
#[cfg(test)]
mod tests;
