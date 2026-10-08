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
//! query it matches the hidden tools and ACTIVATES the matches, so the next
//! request advertises their full schema and the model can call them.
//!
//! Deferred ≠ unregistered: every tool's handler stays registered and
//! dispatchable. Deferral controls only *advertisement*; activation lives in the
//! per-session state the bundle keys by session id, so loading tools in one
//! conversation cannot leak into another.

use std::collections::HashSet;
use std::sync::{Arc, PoisonError, RwLock};

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, RequestEdit, ToolResponse, TurnFrozen};
use model::{Tool, ToolDef};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tool_macro::tool;

// ── Session live state ────────────────────────────────────────────────────

const STATE_OWNER: &str = "tool-search";
const ACTIVE_KEY: &str = "active";
const CATALOG_KEY: &str = "catalog";
const NOTE_KEY: &str = "note";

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

    async fn after_turn(&self, ctx: &CapabilityContext) {
        TurnFrozen::thaw(ctx, STATE_OWNER, NOTE_KEY);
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
        // The note is fixed at the turn's first request: loading a tool
        // mid-turn must not change the system text, which an engine caches.
        // The tool just loaded stays listed until the next turn; the tool
        // list itself shows it.
        let note = TurnFrozen::text(ctx, STATE_OWNER, NOTE_KEY, || {
            discovery_note(&hidden).unwrap_or_default()
        });
        edit.append_system_context(&note);

        // Keep non-deferred tools + activated ones (`search_tools` is itself
        // non-deferred, so it always survives).
        retain_advertised(edit.tool_defs, &active);
    }
}

// ── `search_tools` meta-tool ──────────────────────────────────────────────

/// Arguments for `search_tools`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct SearchToolsArgs {
    /// What you want to do, in a few words (e.g. "fetch a web page", "search
    /// the web", "describe an image"). Matched against the names and
    /// descriptions of tools that aren't loaded yet. Leave empty to load every
    /// available tool.
    #[serde(default)]
    query: String,
}

/// A tool that `search_tools` just loaded.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct LoadedTool {
    /// The tool's name — call it directly on your next step.
    name: String,
    /// What the tool does.
    description: String,
}

/// Typed payload: the tools now loaded and callable.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct SearchToolsData {
    /// Tools now loaded and callable on your next step.
    loaded: Vec<LoadedTool>,
}

impl ToolSearchCapability {
    #[tool(
        name = "search_tools",
        verb = "Load",
        target = "tools[: {query}]",
        description = "Load additional tools that aren't currently available. Pass a short query describing what you need to do (e.g. \"fetch a web page\"); matching tools are loaded and become callable on your next step. Leave the query empty to load every available tool.",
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
                SearchToolsData { loaded: vec![] },
            ));
        }

        let matches = search_catalog(&cat, &args.query);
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
                SearchToolsData { loaded: vec![] },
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
        Ok(ToolResponse::ok(
            format!(
                "Loaded {} tool(s): {names}. Call them directly now.",
                loaded.len()
            ),
            SearchToolsData { loaded },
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
        let head: String = first.chars().take(CAP).collect();
        format!("{}…", head.trim_end())
    }
}

/// The system-prompt note listing hidden tools by name + one-liner, or `None`
/// when nothing is hidden.
fn discovery_note(hidden: &[CatalogEntry]) -> Option<String> {
    if hidden.is_empty() {
        return None;
    }
    let mut s = String::from(
        "Additional tools are available but not loaded — only their names are shown here, to save \
         space. Call `search_tools` with a short query to load the ones you need before calling \
         them:\n",
    );
    for e in hidden {
        s.push_str("- ");
        s.push_str(&e.name);
        s.push_str(" — ");
        s.push_str(&short_desc(&e.description));
        s.push('\n');
    }
    Some(s)
}

/// Match a query against the hidden-tool catalog. An empty query loads
/// everything; otherwise a tool matches when any significant query word (≥3
/// chars) is a case-insensitive substring of its name or description.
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
    cat.iter()
        .filter(|e| {
            let hay = format!("{} {}", e.name, e.description).to_lowercase();
            words.iter().any(|w| hay.contains(w.as_str()))
        })
        .cloned()
        .collect()
}

// ── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests;
