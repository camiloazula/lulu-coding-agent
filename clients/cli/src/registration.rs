//! The capabilities `lulu` registers, in order.
//!
//! Registration order is behaviour: it is the order the dispatcher runs the
//! ordered hooks in (`before_request` and `after_tool` are pipelines over one
//! working copy), and a slot with no configured pick falls back to its first
//! registered candidate. Three dependencies on it are pinned by this module's
//! tests:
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
//! - `web-search-ddg` first among the `web-search` candidates: it is the
//!   default search backend only because it is registered first, and it is
//!   the one that works with no API key (offline-first).
//!
//! The `redaction` engine also runs as a final request-boundary pass inside
//! the agent, independent of this list.

use std::sync::Arc;

use capabilities_core::Capability;
use capability_io::LocalIo;

/// A registry factory: builds a capability for a config.
type CapabilityFactory = Box<dyn Fn(&config::Config) -> Arc<dyn Capability> + Send + Sync>;

/// Every registered capability's name, in registration order. The tests keep
/// it equal to what [`capability_factories`] builds.
pub(crate) const REGISTRATION_ORDER: &[&str] = &[
    "io-local",
    "code",
    "permission",
    "compaction",
    "sanitizer",
    "redaction",
    "workspace-context",
    "memory",
    "grounding",
    "web-search-ddg",
    "web-search-exa",
    "web-search-tavily",
    "web-fetch-direct",
    "tool-search",
    "skills",
    "mcp",
    "vision",
    "browser",
];

/// Register every capability in the process-global registry, in
/// [`REGISTRATION_ORDER`]. Each call stores a factory; nothing is constructed
/// until discovery runs with a config. `memory`, `mcp`, and `browser` are the
/// instances the frontends also hold, so every factory hands out the same one.
pub(crate) fn register_capabilities(
    memory: Arc<dyn Capability>,
    mcp: Arc<dyn Capability>,
    browser: Arc<dyn Capability>,
) {
    let factories = capability_factories(memory, mcp, browser);
    debug_assert_eq!(
        factories.len(),
        REGISTRATION_ORDER.len(),
        "REGISTRATION_ORDER must name every registered capability"
    );
    for factory in factories {
        capabilities_core::register_capability(factory);
    }
}

/// The factories [`register_capabilities`] registers, in order.
fn capability_factories(
    memory: Arc<dyn Capability>,
    mcp: Arc<dyn Capability>,
    browser: Arc<dyn Capability>,
) -> Vec<CapabilityFactory> {
    let shared = |capability: Arc<dyn Capability>| -> CapabilityFactory {
        Box::new(move |_cfg| Arc::clone(&capability))
    };
    vec![
        Box::new(|_cfg| Arc::new(LocalIo::new()) as Arc<dyn Capability>),
        Box::new(|_cfg| capability_code::register()),
        Box::new(|_cfg| capability_permission::register()),
        Box::new(|_cfg| capability_compaction::register()),
        // Before redaction and grounding: see the module docs.
        Box::new(|_cfg| capability_sanitizer::register()),
        // Before grounding: see the module docs.
        Box::new(|_cfg| capability_redaction::register()),
        Box::new(|_cfg| capability_workspace_context::register()),
        shared(memory),
        Box::new(|_cfg| capability_grounding::register()),
        // The first web-search candidate is the default pick: see the module
        // docs.
        Box::new(|_cfg| capability_web_search_ddg::register()),
        Box::new(|_cfg| capability_web_search_exa::register()),
        Box::new(|_cfg| capability_web_search_tavily::register()),
        Box::new(|_cfg| capability_web_fetch::register()),
        Box::new(|_cfg| capability_tool_search::register()),
        Box::new(|_cfg| capability_skills::register()),
        shared(mcp),
        Box::new(|_cfg| capability_vision::register()),
        // Browser control drives the user's installed Chrome. Its tools are
        // deferred (loaded on demand via search_tools); toggle the whole
        // capability at runtime via /capabilities, like every other one.
        shared(browser),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use capabilities_core::{
        capability_statuses_from, instantiate_all_with_registry, register_capability_in,
        CapabilityKind, Registry,
    };

    /// Every capability the binary registers, built in a fresh registry (never
    /// the process-global one), in registration order.
    fn registered() -> Vec<Arc<dyn Capability>> {
        let factories = capability_factories(
            capability_memory::register(),
            capability_mcp::register(),
            capability_browser::register(),
        );
        assert_eq!(
            factories.len(),
            REGISTRATION_ORDER.len(),
            "every factory has a name in REGISTRATION_ORDER"
        );
        let registry = Registry::new();
        for factory in factories {
            register_capability_in(&registry, factory);
        }
        instantiate_all_with_registry(&config::Config::default(), &registry)
    }

    fn position(name: &str) -> usize {
        REGISTRATION_ORDER
            .iter()
            .position(|registered| *registered == name)
            .unwrap_or_else(|| panic!("`{name}` is not registered"))
    }

    #[test]
    fn registration_order_names_what_is_registered() {
        let caps = registered();
        let names: Vec<&str> = caps.iter().map(|cap| cap.name()).collect();
        assert_eq!(names, REGISTRATION_ORDER);
    }

    /// Redaction masks secrets in a tool result in `after_tool`; grounding
    /// records the result as evidence in the same pipeline. Registered after
    /// redaction, grounding only ever holds the masked copy.
    #[test]
    fn redaction_runs_before_grounding() {
        assert!(
            position("redaction") < position("grounding"),
            "redaction must be registered before grounding, so grounding's \
             after_tool records tool results only after secrets are masked"
        );
    }

    /// The sanitizer cleans a tool result in `after_tool`; redaction must scrub
    /// the cleaned text (stripping a colour code can join a secret back
    /// together), and grounding must record the text the model is shown.
    #[test]
    fn sanitizer_runs_before_redaction_and_grounding() {
        assert!(
            position("sanitizer") < position("redaction"),
            "sanitizer must be registered before redaction, so redaction's \
             after_tool scrubs the cleaned tool result"
        );
        assert!(
            position("sanitizer") < position("grounding"),
            "sanitizer must be registered before grounding, so grounding's \
             after_tool records the tool result the model is shown"
        );
    }

    /// With no configured pick, a slot falls back to its first registered
    /// candidate. `web-search-ddg` needs no API key, so it must be that default.
    #[test]
    fn duckduckgo_is_the_default_web_search() {
        let caps = registered();
        let candidates: Vec<&str> = caps
            .iter()
            .filter(|cap| cap.kind() == CapabilityKind::Slot("web-search"))
            .map(|cap| cap.name())
            .collect();
        assert_eq!(
            candidates.first(),
            Some(&"web-search-ddg"),
            "web-search-ddg must be the first web-search candidate registered: \
             an unconfigured slot picks the first, and it is the backend that \
             needs no API key; candidates: {candidates:?}"
        );
        let statuses = capability_statuses_from(&config::Config::default(), &caps);
        let selected: Vec<&str> = statuses
            .iter()
            .filter(|status| status.selected())
            .filter(|status| status.capability().kind() == CapabilityKind::Slot("web-search"))
            .map(|status| status.capability().name())
            .collect();
        assert_eq!(selected, ["web-search-ddg"]);
    }
}
