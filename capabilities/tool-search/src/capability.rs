//! The tool-search capability: its type, `impl Capability`, its request and tool-result hooks,
//! and the `search_tools` tool.

use async_trait::async_trait;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{
    Capability, CapabilityContext, Hooks, RequestEdit, RequestHooks, ToolResponse, ToolResultHooks,
};
use model::{Tool, ToolFault};
use tool_macro::tool;

use crate::state::{active_set, catalog, CatalogEntry};
use crate::tools::tool_search::{
    capped_names, discovery_note, find, no_words, retain_advertised, shown_query, LoadedTool,
    NoWords, SearchToolsArgs, SearchToolsData, NOTHING_TO_LOAD,
};
use crate::ID;

#[derive(Clone)]
pub struct ToolSearchCapability;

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
impl RequestHooks for ToolSearchCapability {
    async fn before_request(&self, ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        // `edit.tool_defs` starts as the FULL set each request. Snapshot the
        // hidden (deferred, not-yet-activated) tools BEFORE filtering so the
        // catalog and the discovery note see them.
        let active = active_set(ctx).read().recover_poisoned().clone();
        let hidden: Vec<CatalogEntry> = edit
            .tool_defs
            .iter()
            .filter(|tool| tool.deferred && !active.contains(&tool.name))
            .map(|tool| CatalogEntry {
                name: tool.name.clone(),
                description: tool.description.clone(),
                listed: !tool.unlisted,
                group: tool.group,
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

#[async_trait]
impl ToolResultHooks for ToolSearchCapability {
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
            .recover_poisoned()
            .iter()
            .any(|entry| entry.name == name);
        if hidden {
            active_set(ctx)
                .write()
                .recover_poisoned()
                .insert(name.to_string());
        }
    }
}

impl ToolSearchCapability {
    #[tool(
        name = "search_tools",
        verb = "Load",
        target = "tools[: {query}]",
        description = "Load more tools by what you need to do. The tools whose name or description has a word of `query` become callable; with no `query` it lists their names and loads none.",
        read_only
    )]
    #[tracing::instrument(name = "tool.search_tools", skip_all, fields(tool.query = %args.query.as_deref().unwrap_or_default()))]
    async fn search_tools(
        &self,
        ctx: CapabilityContext,
        args: SearchToolsArgs,
    ) -> Result<ToolResponse<SearchToolsData>, ToolFault> {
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
                    .filter(|entry| entry.listed)
                    .map(|entry| entry.name.clone())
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
            capped_names(found.named.into_iter().map(|entry| entry.name).collect());

        // Activate the matches so the next request advertises their schema.
        {
            let active = active_set(&ctx);
            let mut act = active.write().recover_poisoned();
            for entry in &matches {
                act.insert(entry.name.clone());
            }
        }

        let loaded: Vec<LoadedTool> = matches
            .iter()
            .map(|entry| LoadedTool {
                name: entry.name.clone(),
                description: entry.description.clone(),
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

#[cfg(test)]
mod tests;
