//! Lulu's capabilities, one feature flag each, named after the capability's
//! folder in `capabilities/`. Each enabled one is re-exported here whole
//! (`lulu_sdk::capabilities::io::LocalIo`), for a caller that configures or
//! holds one itself.
//!
//! [`enabled`] builds them in Lulu's registration order, which is behaviour:
//! it is the order the ordered hooks run in, and a slot with no configured
//! pick falls back to its first candidate. [`registry`] registers the same
//! order for a frontend that discovers its capabilities from a config
//! (`lulu` and the app do; this is the one list). The order has three
//! dependencies, pinned by the tests of `lulu` and of this crate:
//!
//! - `redaction` before `grounding`: redaction masks secrets in a tool result
//!   in `after_tool`, and grounding records that result as evidence in the
//!   same pipeline, so it must only ever see the masked copy.
//! - `sanitizer` before both: it cleans noisy tool output in `after_tool`, so
//!   redaction scrubs the cleaned text (a colour code inside a secret hides it
//!   from every rule until it is stripped), and grounding records what the
//!   model is shown. Its answer clean-up needs no position: `after_finish`
//!   runs only after every `before_finish` (grounding's included) has judged
//!   the raw answer, whatever the order.
//! - `plugins` last: a plugin's hooks run after every in-tree capability's, so
//!   they see the request every one of them has edited (pinned by a test here).
//! - `web-search-ddg` first among the `web-search` candidates: it is the
//!   default search backend only because it is registered first, and it is
//!   the one that works with no API key (offline-first).
//!
//! The `redaction` engine also runs as a final request-boundary pass inside
//! the agent, independent of this list.

use std::sync::Arc;

use agent::{Capability, Registry};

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
#[cfg(feature = "plugins")]
pub use capability_plugins as plugins;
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

/// A capability this build enables: the name it registers under (the
/// capability's own [`Capability::name`]) and how to build it fresh.
struct Entry {
    name: &'static str,
    build: fn() -> Arc<dyn Capability>,
}

/// Every capability this build enables, in Lulu's registration order (see the
/// module docs).
#[allow(
    clippy::vec_init_then_push,
    unused_mut,
    reason = "each push sits behind its own feature flag, which `vec![]` cannot express; \
              with every flag off, nothing is pushed"
)]
fn entries() -> Vec<Entry> {
    let mut all: Vec<Entry> = Vec::new();
    #[cfg(feature = "io")]
    all.push(Entry {
        name: "io-local",
        build: || Arc::new(io::LocalIo::new()),
    });
    #[cfg(feature = "code")]
    all.push(Entry {
        name: "code",
        build: code::register,
    });
    #[cfg(feature = "permission")]
    all.push(Entry {
        name: "permission",
        build: permission::register,
    });
    #[cfg(feature = "compaction")]
    all.push(Entry {
        name: "compaction",
        build: compaction::register,
    });
    // Before redaction and grounding: see the module docs.
    #[cfg(feature = "sanitizer")]
    all.push(Entry {
        name: "sanitizer",
        build: sanitizer::register,
    });
    // Before grounding: see the module docs.
    #[cfg(feature = "redaction")]
    all.push(Entry {
        name: "redaction",
        build: redaction::register,
    });
    #[cfg(feature = "workspace-context")]
    all.push(Entry {
        name: "workspace-context",
        build: workspace_context::register,
    });
    #[cfg(feature = "memory")]
    all.push(Entry {
        name: "memory",
        build: || Arc::new(memory::MemoryCapability::default()),
    });
    #[cfg(feature = "grounding")]
    all.push(Entry {
        name: "grounding",
        build: grounding::register,
    });
    // The first web-search candidate is the default pick: see the module
    // docs.
    #[cfg(feature = "web-search-ddg")]
    all.push(Entry {
        name: "web-search-ddg",
        build: web_search_ddg::register,
    });
    #[cfg(feature = "web-search-exa")]
    all.push(Entry {
        name: "web-search-exa",
        build: web_search_exa::register,
    });
    #[cfg(feature = "web-search-tavily")]
    all.push(Entry {
        name: "web-search-tavily",
        build: web_search_tavily::register,
    });
    #[cfg(feature = "web-search-langsearch")]
    all.push(Entry {
        name: "web-search-langsearch",
        build: web_search_langsearch::register,
    });
    #[cfg(feature = "web-fetch")]
    all.push(Entry {
        name: "web-fetch-direct",
        build: web_fetch::register,
    });
    #[cfg(feature = "tool-search")]
    all.push(Entry {
        name: "tool-search",
        build: tool_search::register,
    });
    #[cfg(feature = "skills")]
    all.push(Entry {
        name: "skills",
        build: skills::register,
    });
    #[cfg(feature = "mcp")]
    all.push(Entry {
        name: "mcp",
        build: || mcp::register(),
    });
    #[cfg(feature = "vision")]
    all.push(Entry {
        name: "vision",
        build: vision::register,
    });
    // Browser control drives the user's installed Chrome. Its tools are
    // deferred (loaded on demand via search_tools); toggle the whole
    // capability at runtime via /capabilities, like every other one.
    #[cfg(feature = "browser")]
    all.push(Entry {
        name: "browser",
        build: || browser::register(),
    });
    // Last, on purpose: a plugin's hooks see the request every other capability
    // has edited, run last in the pipelines and first in `after_turn` (see the
    // module docs and `docs/design/plugins.md`).
    #[cfg(feature = "plugins")]
    all.push(Entry {
        name: "plugins",
        build: plugins::register,
    });
    all
}

/// A fresh instance of every capability this build enables, in Lulu's
/// registration order (see the module docs).
///
/// The memory capability follows the agent's storage: with none given to
/// the builder it stores nothing. None of them reads the Lulu home, except
/// `mcp`, whose server list still comes from its `config.yaml`.
#[must_use]
pub fn enabled() -> Vec<Arc<dyn Capability>> {
    entries().into_iter().map(|entry| (entry.build)()).collect()
}

/// The name each enabled capability registers under, in registration order.
#[must_use]
pub fn order() -> Vec<&'static str> {
    entries().into_iter().map(|entry| entry.name).collect()
}

/// Lulu's registry: every capability this build enables, in registration
/// order. There is no process-global registry; a frontend builds this one and
/// hands it to the agent and its own panels. Each entry is a factory, and
/// nothing is constructed until discovery runs with a config.
///
/// `shared` are the instances the frontend also holds (`memory`, `mcp` and
/// `browser`: it reads their state and drives them), found by their
/// [`Capability::name`]: the registry hands out those very instances, so
/// every factory answers with the one the frontend has. Memory is always
/// among them in a frontend, because only the frontend knows where sessions
/// are stored, and so is `io-local`, built on the folder's project's sources
/// (`agent::project`): the entry's own works in the process's folder alone.
/// A shared instance is the same instance for every agent built from this
/// registry, so what a build configures on it is the last build's (the io
/// capability's `secret_env`, say).
#[must_use]
pub fn registry(shared: impl IntoIterator<Item = Arc<dyn Capability>>) -> Registry {
    let shared: Vec<Arc<dyn Capability>> = shared.into_iter().collect();
    let registry = Registry::new();
    for entry in entries() {
        let held = shared
            .iter()
            .find(|capability| capability.name() == entry.name)
            .cloned();
        agent::capabilities_core::register_capability(&registry, move |_cfg| {
            held.clone().unwrap_or_else(entry.build)
        });
    }
    registry
}
