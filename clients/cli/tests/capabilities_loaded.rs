//! Integration check: the permission and compaction capabilities register and
//! are discovered, and the compaction capability contributes a history
//! maintainer. Runs in its own test binary, so registering into the
//! process-global registry here does not affect other crates' tests.

use capabilities_core::{discover_external, register_capability};
use capability_permission::PermissionConfigExt;
use capability_thinking::ThinkingConfigExt;

#[test]
fn permission_and_compaction_capabilities_are_discovered() {
    register_capability(|_cfg| capability_permission::register());
    register_capability(|_cfg| capability_compaction::register());
    register_capability(|_cfg| capability_thinking::register());

    let cfg = config::load_config();
    let caps = discover_external(&cfg);
    let names: Vec<&str> = caps.iter().map(|c| c.name()).collect();

    assert!(
        names.contains(&"permission"),
        "the permission Slot(\"approval\") capability must be discovered; got {names:?}"
    );
    assert!(
        names.contains(&"compaction"),
        "the compaction capability must be discovered; got {names:?}"
    );
    assert!(
        names.contains(&"thinking"),
        "the thinking capability (Open, enabled by default) must be discovered; got {names:?}"
    );
    assert!(
        caps.iter().any(|c| c.history_maintainer().is_some()),
        "a discovered capability must contribute a HistoryMaintainer"
    );

    // Boot materialization fills each capability's declared defaults into the
    // config (the values the file gets written back with).
    let mut fresh = config::Config::default();
    capabilities_core::materialize_defaults(&mut fresh);
    assert_eq!(
        fresh.permission_mode().as_deref(),
        Some("default"),
        "permission default mode materialized"
    );
    assert_eq!(
        fresh.thinking_effort("anthropic"),
        "low",
        "anthropic thinking effort materialized"
    );
    assert_eq!(
        fresh.thinking_effort("openai"),
        "low",
        "openai thinking effort materialized"
    );
}
