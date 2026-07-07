use super::*;
use config::Config;

struct CfgCap;
impl Capability for CfgCap {
    fn name(&self) -> &'static str {
        "cfgcap-test"
    }
    fn default_config(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut m = serde_json::Map::new();
        m.insert("k".into(), serde_json::Value::String("v".into()));
        m.insert("k2".into(), serde_json::Value::String("d2".into()));
        m
    }
}

struct MandatoryCap;
impl Capability for MandatoryCap {
    fn name(&self) -> &'static str {
        "mandatory-cap-test"
    }
    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Mandatory
    }
}

#[test]
fn materialize_fills_missing_keys_without_overwriting() {
    let registry = Registry::new();
    register_capability_in(&registry, |_| Arc::new(CfgCap) as Arc<dyn Capability>);
    let mut cfg = Config::default();
    // Pre-set one key; materialize must keep it and add the missing one.
    cfg.capabilities
        .entry("cfgcap-test".into())
        .or_default()
        .configurations
        .insert("k".into(), serde_json::Value::String("user".into()));

    // First pass adds the missing key -> dirty; a second pass is a no-op.
    assert!(
        materialize_defaults_with_registry(&mut cfg, &registry),
        "added a key -> dirty"
    );
    assert!(
        !materialize_defaults_with_registry(&mut cfg, &registry),
        "nothing left to add -> not dirty"
    );

    let conf = &cfg.capabilities["cfgcap-test"].configurations;
    assert_eq!(conf["k"], serde_json::json!("user"), "user value preserved");
    assert_eq!(
        conf["k2"],
        serde_json::json!("d2"),
        "missing default filled"
    );
}

#[test]
fn mandatory_capability_survives_master_and_per_capability_disable() {
    let registry = Registry::new();
    register_capability_in(&registry, |_| Arc::new(MandatoryCap) as Arc<dyn Capability>);
    let mut cfg = Config {
        capabilities_active: Some(false),
        ..Config::default()
    };
    cfg.capabilities
        .entry("mandatory-cap-test".into())
        .or_default()
        .enabled = false;

    let discovered = discover_external_with_registry(&cfg, &registry);
    assert!(
        discovered
            .iter()
            .any(|cap| cap.name() == "mandatory-cap-test"),
        "mandatory capabilities must not be disabled by /capabilities or the master switch"
    );
}

#[test]
fn duplicate_capability_names_are_deduped_first_wins() {
    struct DupCap(&'static str);
    impl Capability for DupCap {
        fn name(&self) -> &'static str {
            "duplicate-test-cap"
        }
        fn description(&self) -> &'static str {
            self.0
        }
    }

    let registry = Registry::new();
    register_capability_in(&registry, |_| {
        Arc::new(DupCap("first")) as Arc<dyn Capability>
    });
    register_capability_in(&registry, |_| {
        Arc::new(DupCap("second")) as Arc<dyn Capability>
    });

    let discovered = discover_external_with_registry(&Config::default(), &registry);
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].name(), "duplicate-test-cap");
    assert_eq!(discovered[0].description(), "first");
}

#[test]
fn scoped_registries_do_not_see_each_others_capabilities() {
    struct NamedCap(&'static str);
    impl Capability for NamedCap {
        fn name(&self) -> &'static str {
            self.0
        }
    }

    let left = Registry::new();
    let right = Registry::new();
    register_capability_in(&left, |_| {
        Arc::new(NamedCap("left-cap")) as Arc<dyn Capability>
    });
    register_capability_in(&right, |_| {
        Arc::new(NamedCap("right-cap")) as Arc<dyn Capability>
    });

    let left_caps = discover_external_with_registry(&Config::default(), &left);
    let right_caps = discover_external_with_registry(&Config::default(), &right);

    assert_eq!(left_caps.len(), 1);
    assert_eq!(left_caps[0].name(), "left-cap");
    assert_eq!(right_caps.len(), 1);
    assert_eq!(right_caps[0].name(), "right-cap");
}

#[test]
fn unknown_configured_slot_pick_leaves_slot_unfilled() {
    struct IoCap(&'static str);
    impl Capability for IoCap {
        fn name(&self) -> &'static str {
            self.0
        }
        fn kind(&self) -> CapabilityKind {
            CapabilityKind::Slot("io")
        }
    }

    let registry = Registry::new();
    register_capability_in(&registry, |_| {
        Arc::new(IoCap("local-io")) as Arc<dyn Capability>
    });
    let mut cfg = Config::default();
    cfg.set_capability_slot("io", "remote-io-typo");

    let discovered = discover_external_with_registry(&cfg, &registry);
    assert!(
        discovered.iter().all(|cap| cap.name() != "local-io"),
        "a configured-but-unknown io slot pick must not fall back to local io"
    );
    assert!(discovered.is_empty(), "the io slot should be left unfilled");
}

#[test]
fn missing_slot_pick_uses_first_registered_enabled_default() {
    struct IoCap(&'static str);
    impl Capability for IoCap {
        fn name(&self) -> &'static str {
            self.0
        }
        fn kind(&self) -> CapabilityKind {
            CapabilityKind::Slot("io")
        }
    }

    let registry = Registry::new();
    register_capability_in(&registry, |_| {
        Arc::new(IoCap("local-io-default")) as Arc<dyn Capability>
    });
    register_capability_in(&registry, |_| {
        Arc::new(IoCap("remote-io")) as Arc<dyn Capability>
    });

    let discovered = discover_external_with_registry(&Config::default(), &registry);
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].name(), "local-io-default");
}

#[test]
fn disabled_configured_slot_pick_leaves_slot_unfilled() {
    struct IoCap;
    impl Capability for IoCap {
        fn name(&self) -> &'static str {
            "local-io"
        }
        fn kind(&self) -> CapabilityKind {
            CapabilityKind::Slot("io")
        }
    }

    let registry = Registry::new();
    register_capability_in(&registry, |_| Arc::new(IoCap) as Arc<dyn Capability>);
    let mut cfg = Config::default();
    cfg.set_capability_slot("io", "local-io");
    cfg.capabilities
        .entry("local-io".into())
        .or_default()
        .enabled = false;

    let discovered = discover_external_with_registry(&cfg, &registry);
    assert!(
        discovered.is_empty(),
        "disabled Slot capabilities are not loaded"
    );
}

#[test]
fn locked_open_capability_survives_disable() {
    struct LockedOpenCap;
    impl Capability for LockedOpenCap {
        fn name(&self) -> &'static str {
            "locked-open"
        }
        fn locked(&self) -> bool {
            true
        }
    }

    let registry = Registry::new();
    register_capability_in(&registry, |_| {
        Arc::new(LockedOpenCap) as Arc<dyn Capability>
    });
    let mut cfg = Config::default();
    cfg.capabilities
        .entry("locked-open".into())
        .or_default()
        .enabled = false;

    let discovered = discover_external_with_registry(&cfg, &registry);
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].name(), "locked-open");
}

#[test]
fn locked_slot_capability_survives_disable() {
    struct LockedSlotCap;
    impl Capability for LockedSlotCap {
        fn name(&self) -> &'static str {
            "locked-slot"
        }
        fn kind(&self) -> CapabilityKind {
            CapabilityKind::Slot("locked")
        }
        fn locked(&self) -> bool {
            true
        }
    }

    let registry = Registry::new();
    register_capability_in(&registry, |_| {
        Arc::new(LockedSlotCap) as Arc<dyn Capability>
    });
    let mut cfg = Config::default();
    cfg.set_capability_slot("locked", "locked-slot");
    cfg.capabilities
        .entry("locked-slot".into())
        .or_default()
        .enabled = false;

    let discovered = discover_external_with_registry(&cfg, &registry);
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].name(), "locked-slot");
}
