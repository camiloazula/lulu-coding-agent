//! Integration check: the permission and compaction capabilities register and
//! are discovered, and the compaction capability contributes a history
//! maintainer.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use agent::capabilities_core::{discover_external, register_capability, Registry};
use capability_permission::PermissionConfigExt;

#[test]
fn permission_and_compaction_capabilities_are_discovered() {
    let registry = Registry::new();
    register_capability(&registry, |_cfg| capability_permission::register());
    register_capability(&registry, |_cfg| capability_compaction::register());

    let cfg = agent::config::load_config();
    let capabilities = discover_external(&cfg, &registry);
    let names: Vec<&str> = capabilities.iter().map(|c| c.name()).collect();

    assert!(
        names.contains(&"permission"),
        "the permission Slot(\"approval\") capability must be discovered; got {names:?}"
    );
    assert!(
        names.contains(&"compaction"),
        "the compaction capability must be discovered; got {names:?}"
    );
    assert!(
        capabilities.iter().any(|c| {
            agent::capabilities_core::Provided::of(c.as_ref())
                .take::<dyn agent::capabilities_core::HistoryMaintainer>()
                .is_some()
        }),
        "a discovered capability must contribute a HistoryMaintainer"
    );

    // Boot materialization fills each capability's declared defaults into the
    // config (the values the file gets written back with).
    let mut fresh = agent::Config::default();
    agent::capabilities_core::materialize_defaults(&mut fresh, &registry);
    assert_eq!(
        fresh.permission_mode().as_deref(),
        Some("auto"),
        "permission default mode materialized"
    );
}
