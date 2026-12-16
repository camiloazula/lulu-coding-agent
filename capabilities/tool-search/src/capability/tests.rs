use super::*;
use std::collections::HashSet;

use model::ToolDef;

use crate::tools::tool_search::{
    query_words, short_desc, tokens, word_matches, MAX_LOADED_PER_SEARCH, MAX_NAMED,
    MAX_QUERY_WORDS,
};

mod catalog;
mod loading;
mod matching;
mod metadata;

fn def(name: &str, deferred: bool) -> ToolDef {
    let tool_def = ToolDef::new(name, format!("desc for {name}"), serde_json::json!({}));
    if deferred {
        tool_def.deferred()
    } else {
        tool_def
    }
}

/// Run one `before_request` over `defs` and return the advertised names and
/// the note.
async fn request(
    capability: &ToolSearchCapability,
    ctx: &CapabilityContext,
    defs: &[ToolDef],
) -> (Vec<String>, String) {
    let mut tools = defs.to_vec();
    let mut messages = Vec::new();
    let mut suffix = String::new();
    let mut edit = RequestEdit {
        messages: &mut messages,
        system_suffix: &mut suffix,
        tool_defs: &mut tools,
    };
    capability.before_request(ctx, &mut edit).await;
    (
        tools.into_iter().map(|listed| listed.name).collect(),
        suffix,
    )
}

fn entry(name: &str, description: &str) -> CatalogEntry {
    CatalogEntry {
        name: name.into(),
        description: description.into(),
        listed: true,
        group: None,
    }
}

/// The names `find` loads, and the names it only names.
fn found(cat: &[CatalogEntry], query: &str) -> (Vec<String>, Vec<String>) {
    let found = find(cat, query);
    (
        found
            .loaded
            .into_iter()
            .map(|loaded_entry| loaded_entry.name)
            .collect(),
        found
            .named
            .into_iter()
            .map(|loaded_entry| loaded_entry.name)
            .collect(),
    )
}

fn loaded(cat: &[CatalogEntry], query: &str) -> Vec<String> {
    found(cat, query).0
}
