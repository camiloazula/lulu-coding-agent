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
//! engine-owned session state so loading tools in one conversation cannot leak
//! into another.

use std::collections::HashSet;
use std::sync::{Arc, PoisonError, RwLock};

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, RequestEdit, ToolResponse};
use model::{Tool, ToolDef};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tool_macro::tool;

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
        "On-demand tool loading."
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
mod tests {
    use super::*;

    fn def(name: &str, deferred: bool) -> ToolDef {
        let d = ToolDef::new(name, format!("desc for {name}"), serde_json::json!({}));
        if deferred {
            d.deferred()
        } else {
            d
        }
    }

    #[test]
    fn tool_metadata_is_complete() {
        capabilities_core::check_tool_metadata(&ToolSearchCapability.tools()).unwrap();
    }

    #[test]
    fn retain_keeps_core_and_active_drops_hidden() {
        let mut defs = vec![
            def("read", false),
            def("web_fetch", true),
            def("web_search", true),
        ];
        let mut active = HashSet::new();
        active.insert("web_search".to_string());
        retain_advertised(&mut defs, &active);
        let names: Vec<&str> = defs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            names,
            ["read", "web_search"],
            "core + activated kept; hidden dropped"
        );
    }

    #[test]
    fn search_matches_by_word_and_empty_loads_all() {
        let cat = vec![
            CatalogEntry {
                name: "web_fetch".into(),
                description: "Fetch a URL and return content".into(),
            },
            CatalogEntry {
                name: "describe_image".into(),
                description: "Analyze an image".into(),
            },
        ];
        let hits = search_catalog(&cat, "fetch a web page");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "web_fetch");
        // Empty query loads everything.
        assert_eq!(search_catalog(&cat, "  ").len(), 2);
        // Only-short-words query matches nothing (no significant tokens).
        assert!(search_catalog(&cat, "an a").is_empty());
    }

    #[test]
    fn short_desc_takes_first_sentence_and_caps() {
        assert_eq!(short_desc("Fetch a URL. Then more."), "Fetch a URL");
        let long = "x".repeat(150);
        assert!(short_desc(&long).chars().count() <= 101); // 100 + ellipsis
    }

    #[test]
    fn discovery_note_lists_hidden_or_none() {
        assert!(discovery_note(&[]).is_none());
        let note = discovery_note(&[CatalogEntry {
            name: "web_fetch".into(),
            description: "Fetch a URL and return its content.".into(),
        }])
        .expect("hidden tools produce a note");
        assert!(note.contains("search_tools"));
        assert!(note.contains("web_fetch"));
    }

    #[tokio::test]
    async fn before_request_filters_and_search_tools_activates() {
        let cap = ToolSearchCapability;
        let ctx = CapabilityContext::detached();
        let mut messages = Vec::new();
        let mut suffix = String::new();
        let mut tools = vec![def("read", false), def("web_fetch", true)];
        let mut thinking = None;

        // First request: web_fetch is hidden, discovery note mentions it.
        {
            let mut edit = RequestEdit {
                messages: &mut messages,
                system_suffix: &mut suffix,
                tool_defs: &mut tools,
                thinking: &mut thinking,
            };
            cap.before_request(&ctx, &mut edit).await;
        }
        assert_eq!(
            tools.iter().map(|t| t.name.clone()).collect::<Vec<_>>(),
            ["read"]
        );
        assert!(suffix.contains("web_fetch"), "hidden tool surfaced by name");

        // Model loads it.
        let resp = cap
            .search_tools(
                ctx.clone(),
                SearchToolsArgs {
                    query: "fetch a url".into(),
                },
            )
            .await
            .unwrap();
        assert_eq!(resp.data.unwrap().loaded.len(), 1);

        // Next request: now activated, so web_fetch is advertised.
        let mut tools2 = vec![def("read", false), def("web_fetch", true)];
        let mut suffix2 = String::new();
        {
            let mut edit = RequestEdit {
                messages: &mut messages,
                system_suffix: &mut suffix2,
                tool_defs: &mut tools2,
                thinking: &mut thinking,
            };
            cap.before_request(&ctx, &mut edit).await;
        }
        assert!(
            tools2.iter().any(|t| t.name == "web_fetch"),
            "activated tool is advertised on the next request"
        );

        ctx.session_state.clear();
        let mut tools3 = vec![def("read", false), def("web_fetch", true)];
        let mut suffix3 = String::new();
        {
            let mut edit = RequestEdit {
                messages: &mut messages,
                system_suffix: &mut suffix3,
                tool_defs: &mut tools3,
                thinking: &mut thinking,
            };
            cap.before_request(&ctx, &mut edit).await;
        }
        assert_eq!(
            tools3.iter().map(|t| t.name.clone()).collect::<Vec<_>>(),
            ["read"],
            "session reset clears activated deferred tools"
        );
        assert!(suffix3.contains("web_fetch"));
    }

    #[tokio::test]
    async fn dry_run_preview_does_not_replace_live_catalog() {
        let cap = ToolSearchCapability;
        let ctx = CapabilityContext::detached();
        let mut messages = Vec::new();
        let mut thinking = None;

        let mut live_suffix = String::new();
        let mut live_tools = vec![def("read", false), def("web_fetch", true)];
        {
            let mut edit = RequestEdit {
                messages: &mut messages,
                system_suffix: &mut live_suffix,
                tool_defs: &mut live_tools,
                thinking: &mut thinking,
            };
            cap.before_request(&ctx, &mut edit).await;
        }

        let mut preview_ctx = ctx.clone();
        preview_ctx.dry_run = true;
        let mut preview_suffix = String::new();
        let mut preview_tools = vec![def("read", false), def("image_describe", true)];
        {
            let mut edit = RequestEdit {
                messages: &mut messages,
                system_suffix: &mut preview_suffix,
                tool_defs: &mut preview_tools,
                thinking: &mut thinking,
            };
            cap.before_request(&preview_ctx, &mut edit).await;
        }
        assert!(preview_suffix.contains("image_describe"));
        assert_eq!(
            preview_tools
                .iter()
                .map(|t| t.name.clone())
                .collect::<Vec<_>>(),
            ["read"],
            "dry-run still filters the disposable preview tool list"
        );

        let no_preview_tool = cap
            .search_tools(
                ctx.clone(),
                SearchToolsArgs {
                    query: "image".into(),
                },
            )
            .await
            .unwrap();
        assert!(
            no_preview_tool.data.unwrap().loaded.is_empty(),
            "dry-run catalog must not become visible to the live search_tools handler"
        );

        let live_tool = cap
            .search_tools(
                ctx,
                SearchToolsArgs {
                    query: "fetch".into(),
                },
            )
            .await
            .unwrap();
        assert_eq!(live_tool.data.unwrap().loaded[0].name, "web_fetch");
    }

    #[tokio::test]
    async fn activated_deferred_tools_are_session_scoped() {
        let cap = ToolSearchCapability;
        let ctx_one = CapabilityContext::detached();
        let ctx_two = CapabilityContext::detached();
        let mut messages = Vec::new();
        let mut thinking = None;

        for ctx in [&ctx_one, &ctx_two] {
            let mut suffix = String::new();
            let mut tools = vec![def("read", false), def("web_fetch", true)];
            let mut edit = RequestEdit {
                messages: &mut messages,
                system_suffix: &mut suffix,
                tool_defs: &mut tools,
                thinking: &mut thinking,
            };
            cap.before_request(ctx, &mut edit).await;
        }

        cap.search_tools(
            ctx_one.clone(),
            SearchToolsArgs {
                query: "fetch".into(),
            },
        )
        .await
        .unwrap();

        let mut suffix_one = String::new();
        let mut tools_one = vec![def("read", false), def("web_fetch", true)];
        let mut edit_one = RequestEdit {
            messages: &mut messages,
            system_suffix: &mut suffix_one,
            tool_defs: &mut tools_one,
            thinking: &mut thinking,
        };
        cap.before_request(&ctx_one, &mut edit_one).await;

        let mut suffix_two = String::new();
        let mut tools_two = vec![def("read", false), def("web_fetch", true)];
        let mut edit_two = RequestEdit {
            messages: &mut messages,
            system_suffix: &mut suffix_two,
            tool_defs: &mut tools_two,
            thinking: &mut thinking,
        };
        cap.before_request(&ctx_two, &mut edit_two).await;

        assert!(tools_one.iter().any(|t| t.name == "web_fetch"));
        assert_eq!(
            tools_two.iter().map(|t| t.name.clone()).collect::<Vec<_>>(),
            ["read"],
            "activation in one session must not leak to another"
        );
    }
}
