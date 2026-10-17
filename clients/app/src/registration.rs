//! The capabilities the app registers, in order: what `lulu` registers
//! (`clients/cli/src/registration.rs`), copied, because the app never depends
//! on the TUI crate. #453 moves registration into the SDK so both read one
//! list; until then a change there is made here too.
//!
//! Registration order is behaviour: it is the order the dispatcher runs the
//! ordered hooks in, and a slot with no configured pick falls back to its
//! first registered candidate. The tests below pin the three dependencies the
//! TUI's pin: the sanitizer before redaction before grounding, and
//! `web-search-ddg` first among the `web-search` candidates.

use std::sync::Arc;

use agent::capabilities_core::{Capability, Registry};
use capability_io::LocalIo;

/// A registry factory: builds a capability for a config.
type CapabilityFactory = Box<dyn Fn(&agent::Config) -> Arc<dyn Capability> + Send + Sync>;

/// Every registered capability's name, in registration order.
pub const REGISTRATION_ORDER: &[&str] = &[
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
    "web-search-langsearch",
    "web-fetch-direct",
    "tool-search",
    "skills",
    "mcp",
    "vision",
    "browser",
];

/// The app's registry: every capability, in [`REGISTRATION_ORDER`]. `memory`,
/// `mcp` and `browser` are the instances the app also holds, so every
/// factory hands out the same one.
pub fn capability_registry(
    memory: Arc<dyn Capability>,
    mcp: Arc<dyn Capability>,
    browser: Arc<dyn Capability>,
) -> Registry {
    let registry = Registry::new();
    for factory in capability_factories(memory, mcp, browser) {
        agent::capabilities_core::register_capability(&registry, factory);
    }
    registry
}

/// The factories [`capability_registry`] registers, in order.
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
        Box::new(|_cfg| capability_web_search_langsearch::register()),
        Box::new(|_cfg| capability_web_fetch::register()),
        Box::new(|_cfg| capability_tool_search::register()),
        Box::new(|_cfg| capability_skills::register()),
        shared(mcp),
        Box::new(|_cfg| capability_vision::register()),
        shared(browser),
    ]
}

#[cfg(test)]
mod tests {
    use agent::capabilities_core::{capability_statuses_from, instantiate_all, CapabilityKind};

    use super::*;

    fn registered() -> Vec<Arc<dyn Capability>> {
        let registry = capability_registry(
            capability_memory::register(),
            capability_mcp::register(),
            capability_browser::register(),
        );
        instantiate_all(&agent::Config::default(), &registry)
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

    #[test]
    fn the_sanitizer_runs_before_redaction_before_grounding() {
        assert!(position("sanitizer") < position("redaction"));
        assert!(position("redaction") < position("grounding"));
    }

    #[test]
    fn duckduckgo_is_the_default_web_search() {
        let caps = registered();
        let statuses = capability_statuses_from(&agent::Config::default(), &caps);
        let selected: Vec<&str> = statuses
            .iter()
            .filter(|status| status.selected())
            .filter(|status| status.capability().kind() == CapabilityKind::Slot("web-search"))
            .map(|status| status.capability().name())
            .collect();
        assert_eq!(selected, ["web-search-ddg"]);
    }
}
