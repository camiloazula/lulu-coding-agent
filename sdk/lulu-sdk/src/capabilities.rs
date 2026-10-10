//! Lulu's capabilities, one feature flag each, named after the capability's
//! folder in `capabilities/`. Each enabled one is re-exported here whole
//! (`lulu_sdk::capabilities::io::LocalIo`), for a caller that configures or
//! holds one itself.
//!
//! [`enabled`] builds them in Lulu's registration order, which is behaviour:
//! it is the order the ordered hooks run in, and a slot with no configured
//! pick falls back to its first candidate. So `sanitizer` comes before
//! `redaction`, which comes before `grounding` (each cleans a tool result
//! before the next one sees it), and `web-search-ddg`, the backend that needs
//! no key, is the first search backend. The `lulu` binary registers the same
//! order (`clients/cli/src/registration.rs`).

use std::sync::Arc;

use agent::Capability;

#[cfg(feature = "browser")]
pub use capability_browser as browser;
#[cfg(feature = "code")]
pub use capability_code as code;
#[cfg(feature = "compaction")]
pub use capability_compaction as compaction;
#[cfg(feature = "grounding")]
pub use capability_grounding as grounding;
#[cfg(feature = "io")]
pub use capability_io as io;
#[cfg(feature = "mcp")]
pub use capability_mcp as mcp;
#[cfg(feature = "memory")]
pub use capability_memory as memory;
#[cfg(feature = "permission")]
pub use capability_permission as permission;
#[cfg(feature = "redaction")]
pub use capability_redaction as redaction;
#[cfg(feature = "sanitizer")]
pub use capability_sanitizer as sanitizer;
#[cfg(feature = "skills")]
pub use capability_skills as skills;
#[cfg(feature = "tool-search")]
pub use capability_tool_search as tool_search;
#[cfg(feature = "vision")]
pub use capability_vision as vision;
#[cfg(feature = "web-fetch")]
pub use capability_web_fetch as web_fetch;
#[cfg(feature = "web-search-ddg")]
pub use capability_web_search_ddg as web_search_ddg;
#[cfg(feature = "web-search-exa")]
pub use capability_web_search_exa as web_search_exa;
#[cfg(feature = "web-search-langsearch")]
pub use capability_web_search_langsearch as web_search_langsearch;
#[cfg(feature = "web-search-tavily")]
pub use capability_web_search_tavily as web_search_tavily;
#[cfg(feature = "workspace-context")]
pub use capability_workspace_context as workspace_context;

/// A fresh instance of every capability this build enables, in Lulu's
/// registration order (see the module docs).
///
/// The memory capability follows the agent's storage: with none given to
/// the builder it stores nothing. None of them reads the Lulu home, except
/// `mcp`, whose server list still comes from its `config.yaml`.
#[must_use]
#[allow(
    clippy::vec_init_then_push,
    unused_mut,
    reason = "each push sits behind its own feature flag, which `vec![]` cannot express; \
              with every flag off, nothing is pushed"
)]
pub fn enabled() -> Vec<Arc<dyn Capability>> {
    let mut all: Vec<Arc<dyn Capability>> = Vec::new();
    #[cfg(feature = "io")]
    all.push(Arc::new(io::LocalIo::new()));
    #[cfg(feature = "code")]
    all.push(code::register());
    #[cfg(feature = "permission")]
    all.push(permission::register());
    #[cfg(feature = "compaction")]
    all.push(compaction::register());
    #[cfg(feature = "sanitizer")]
    all.push(sanitizer::register());
    #[cfg(feature = "redaction")]
    all.push(redaction::register());
    #[cfg(feature = "workspace-context")]
    all.push(workspace_context::register());
    #[cfg(feature = "memory")]
    all.push(Arc::new(memory::MemoryCapability::default()));
    #[cfg(feature = "grounding")]
    all.push(grounding::register());
    #[cfg(feature = "web-search-ddg")]
    all.push(web_search_ddg::register());
    #[cfg(feature = "web-search-exa")]
    all.push(web_search_exa::register());
    #[cfg(feature = "web-search-tavily")]
    all.push(web_search_tavily::register());
    #[cfg(feature = "web-search-langsearch")]
    all.push(web_search_langsearch::register());
    #[cfg(feature = "web-fetch")]
    all.push(web_fetch::register());
    #[cfg(feature = "tool-search")]
    all.push(tool_search::register());
    #[cfg(feature = "skills")]
    all.push(skills::register());
    #[cfg(feature = "mcp")]
    all.push(mcp::register());
    #[cfg(feature = "vision")]
    all.push(vision::register());
    #[cfg(feature = "browser")]
    all.push(browser::register());
    all
}
