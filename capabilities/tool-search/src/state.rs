//! The tool search's per-session state: the tools the model loaded, and the catalog of the
//! hidden ones that `search_tools` searches.

use std::collections::HashSet;
use std::sync::{Arc, RwLock};

use capabilities_core::CapabilityContext;

const STATE_OWNER: &str = "tool-search";
const ACTIVE_KEY: &str = "active";
const CATALOG_KEY: &str = "catalog";

/// Names of deferred tools the model has activated this session. Starts empty;
/// `search_tools` inserts matches; `before_request` keeps these advertised.
pub(crate) fn active_set(ctx: &CapabilityContext) -> Arc<RwLock<HashSet<String>>> {
    ctx.session.state.get_or_insert_with(
        STATE_OWNER,
        ACTIVE_KEY,
        RwLock::<HashSet<String>>::default,
    )
}

/// Catalog of currently-hidden deferred tools, snapshotted each request by
/// `before_request` from the full tool list — so the `search_tools` handler,
/// which never sees the tool list, has something to search.
pub(crate) fn catalog(ctx: &CapabilityContext) -> Arc<RwLock<Vec<CatalogEntry>>> {
    ctx.session.state.get_or_insert_with(
        STATE_OWNER,
        CATALOG_KEY,
        RwLock::<Vec<CatalogEntry>>::default,
    )
}

#[derive(Clone)]
pub(crate) struct CatalogEntry {
    pub(crate) name: String,
    /// The tool's full description (matched against for search); the discovery
    /// note shows only a shortened form via [`short_desc`](crate::short_desc).
    pub(crate) description: String,
    /// Whether the discovery note names the tool; an unlisted one is found
    /// only by its exact name (see [`ToolDef::unlisted`](model::ToolDef::unlisted)).
    pub(crate) listed: bool,
    /// The note line it shares with its capability's other hidden tools
    /// ([`ToolDef::group`](model::ToolDef::group)); `None` for a line of its own.
    pub(crate) group: Option<&'static str>,
}
