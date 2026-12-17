//! Tests of what a rebuild binds and configures, and who owns the capabilities.

use capabilities_core::RecoverPoisonedLock;

use super::*;

/// The former `build_agent_propagates_model_resolution_errors` test is gone:
/// `BundleOptions::model` is a `ModelRef`, so a malformed selection
/// cannot reach `build_bundle`: its shape is checked where the string is
/// accepted (`model::provider`'s parse tests), and a provider nothing
/// configures resolves to a handle that says so on every request.
#[test]
fn build_agent_configures_reused_capabilities_on_reload() {
    struct ConfigureCap {
        seen: Arc<Mutex<Vec<String>>>,
    }
    impl Capability for ConfigureCap {
        fn name(&self) -> &'static str {
            "configure-test-cap"
        }
        fn configure(&self, cfg: &Config) {
            self.seen
                .lock()
                .recover_poisoned()
                .push(cfg.capability_config_str("configure-test-cap", "value", ""));
        }
    }

    let registry = Arc::new(Registry::new());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen_for_factory = seen.clone();
    capabilities_core::register_capability(&registry, move |_| {
        Arc::new(ConfigureCap {
            seen: seen_for_factory.clone(),
        }) as Arc<dyn Capability>
    });

    let mut cfg1 = Config::default();
    cfg1.set_capability_config_str("configure-test-cap", "value", "first");
    let bundle1 = build_bundle(BundleOptions {
        model: Some("openai:test-model".parse().unwrap()),
        config: Some(cfg1),
        registry: Some(registry.clone()),
        existing_capabilities: None,
        ..BundleOptions::default()
    })
    .expect("valid first bundle");

    let mut cfg2 = (*bundle1.config).clone();
    cfg2.set_capability_config_str("configure-test-cap", "value", "second");
    let _bundle2 = build_bundle(BundleOptions {
        model: Some("openai:test-model".parse().unwrap()),
        config: Some(cfg2),
        registry: Some(registry),
        existing_capabilities: Some((
            bundle1.config.clone(),
            bundle1.capability_set(),
            bundle1.session_states(),
        )),
        ..BundleOptions::default()
    })
    .expect("valid rebuilt bundle");

    let got = seen.lock().recover_poisoned().clone();
    assert_eq!(got, ["first", "second"]);
}

/// The secret store the client gave reaches the capabilities, and a
/// rebuild (a model or config switch) binds it again: one that dropped it
/// would leave every MCP server's key missing from then on.
#[test]
fn a_rebuild_binds_the_secret_store_again() {
    struct StoreCap {
        bound: Arc<Mutex<Vec<bool>>>,
    }
    impl Capability for StoreCap {
        fn name(&self) -> &'static str {
            "secret-store-test-cap"
        }

        fn bind_resources(&self, resources: &CapabilityResources) {
            self.bound
                .lock()
                .recover_poisoned()
                .push(resources.credentials().is_some());
        }
    }

    let registry = Arc::new(Registry::new());
    let bound = Arc::new(Mutex::new(Vec::new()));
    let for_factory = bound.clone();
    capabilities_core::register_capability(&registry, move |_| {
        Arc::new(StoreCap {
            bound: for_factory.clone(),
        }) as Arc<dyn Capability>
    });
    let store: Arc<dyn CredentialStore> = Arc::new(config::credentials::MemoryStore::new());
    let first = build_bundle(BundleOptions {
        model: Some("openai:test-model".parse().unwrap()),
        config: Some(Config::default()),
        registry: Some(registry),
        secret_store: Some(store),
        ..BundleOptions::default()
    })
    .expect("valid first bundle");
    let cfg = (*first.config).clone();
    build_bundle(crate::op_loop::build_main_agent_options(
        Some("openai:other-model".parse().unwrap()),
        cfg,
        Some(&first),
    ))
    .expect("valid rebuilt bundle");

    assert_eq!(*bound.lock().recover_poisoned(), [true, true]);
}

#[test]
fn build_agent_binds_typed_resources_before_configuration() {
    struct TestCodeIntelligence;

    #[async_trait::async_trait]
    impl CodeIntelligence for TestCodeIntelligence {
        async fn repo_map(
            &self,
            _request: RepoMapRequest,
        ) -> Result<serde_json::Value, model::ToolFault> {
            Err("unused in resource binding test".into())
        }

        async fn detect_languages(
            &self,
            _request: DetectLanguagesRequest,
        ) -> Result<serde_json::Value, model::ToolFault> {
            Err("unused in resource binding test".into())
        }

        async fn ast_search(
            &self,
            _request: AstSearchRequest,
        ) -> Result<serde_json::Value, model::ToolFault> {
            Err("unused in resource binding test".into())
        }
    }

    struct ProviderCap;
    impl Capability for ProviderCap {
        fn name(&self) -> &'static str {
            "resource-provider-test-cap"
        }

        fn provide(&self, out: &mut Provided) {
            out.provide::<dyn CodeIntelligence>(Arc::new(TestCodeIntelligence));
        }
    }

    struct ConsumerCap {
        events: Arc<Mutex<Vec<&'static str>>>,
    }
    impl Capability for ConsumerCap {
        fn name(&self) -> &'static str {
            "resource-consumer-test-cap"
        }

        fn bind_resources(&self, resources: &CapabilityResources) {
            if resources.get::<dyn CodeIntelligence>().is_some() {
                self.events.lock().recover_poisoned().push("bind");
            }
        }

        fn configure(&self, _cfg: &Config) {
            self.events.lock().recover_poisoned().push("configure");
        }
    }

    let registry = Arc::new(Registry::new());
    capabilities_core::register_capability(&registry, |_| {
        Arc::new(ProviderCap) as Arc<dyn Capability>
    });
    let events = Arc::new(Mutex::new(Vec::new()));
    let consumer_events = events.clone();
    capabilities_core::register_capability(&registry, move |_| {
        Arc::new(ConsumerCap {
            events: consumer_events.clone(),
        }) as Arc<dyn Capability>
    });

    build_bundle(BundleOptions {
        model: Some("openai:test-model".parse().unwrap()),
        config: Some(Config::default()),
        registry: Some(registry),
        existing_capabilities: None,
        ..BundleOptions::default()
    })
    .expect("valid bundle with typed resource provider");

    assert_eq!(*events.lock().recover_poisoned(), ["bind", "configure"]);
}

#[test]
fn failed_rebuild_does_not_mutate_reused_capability_bindings() {
    struct MutableWorkspaceCap {
        root: Arc<Mutex<std::path::PathBuf>>,
    }
    impl Capability for MutableWorkspaceCap {
        fn name(&self) -> &'static str {
            "mutable-workspace-test-cap"
        }

        fn provide(&self, out: &mut Provided) {
            out.provide::<WorkspaceDirs>(vec![self.root.lock().recover_poisoned().clone()]);
        }
    }

    struct BindingProbeCap {
        bindings: Arc<Mutex<Vec<std::path::PathBuf>>>,
    }
    impl Capability for BindingProbeCap {
        fn name(&self) -> &'static str {
            "binding-probe-test-cap"
        }

        fn bind_resources(&self, resources: &CapabilityResources) {
            let workspace_dirs = resources.workspace_dirs();
            if let Some(root) = workspace_dirs.first() {
                self.bindings.lock().recover_poisoned().push(root.clone());
            }
        }
    }

    struct ConditionalToolCap {
        invalid: Arc<AtomicBool>,
    }
    impl Capability for ConditionalToolCap {
        fn name(&self) -> &'static str {
            "conditional-tool-test-cap"
        }

        fn tools(&self) -> Vec<Tool<CapabilityContext>> {
            let description = if self.invalid.load(Ordering::SeqCst) {
                ""
            } else {
                "A valid test tool."
            };
            vec![Tool::from_def(
                model::ToolDef::new(
                    "conditional_test_tool",
                    description,
                    serde_json::json!({"type": "object", "properties": {}}),
                ),
                |_ctx: CapabilityContext, _args| async { Ok::<_, String>("{}".to_string()) },
            )]
        }
    }

    let root = Arc::new(Mutex::new(std::path::PathBuf::from("old-root")));
    let bindings = Arc::new(Mutex::new(Vec::new()));
    let invalid = Arc::new(AtomicBool::new(false));
    let registry = Arc::new(Registry::new());

    let workspace: Arc<dyn Capability> = Arc::new(MutableWorkspaceCap { root: root.clone() });
    let probe: Arc<dyn Capability> = Arc::new(BindingProbeCap {
        bindings: bindings.clone(),
    });
    let conditional_tool: Arc<dyn Capability> = Arc::new(ConditionalToolCap {
        invalid: invalid.clone(),
    });
    capabilities_core::register_capability(&registry, move |_| workspace.clone());
    capabilities_core::register_capability(&registry, move |_| probe.clone());
    capabilities_core::register_capability(&registry, move |_| conditional_tool.clone());

    let bundle = build_bundle(BundleOptions {
        model: Some("openai:test-model".parse().unwrap()),
        config: Some(Config::default()),
        registry: Some(registry.clone()),
        existing_capabilities: None,
        ..BundleOptions::default()
    })
    .expect("initial bundle should bind the original workspace");
    assert_eq!(
        *bindings.lock().recover_poisoned(),
        [std::path::PathBuf::from("old-root")]
    );

    *root.lock().recover_poisoned() = std::path::PathBuf::from("candidate-root");
    invalid.store(true, Ordering::SeqCst);
    let error = build_bundle(BundleOptions {
        model: Some("openai:test-model".parse().unwrap()),
        config: Some((*bundle.config).clone()),
        registry: Some(registry),
        existing_capabilities: Some((
            bundle.config.clone(),
            bundle.capability_set(),
            bundle.session_states(),
        )),
        ..BundleOptions::default()
    })
    .err()
    .expect("invalid candidate metadata must reject the rebuild");

    assert!(matches!(error, BundleBuildError::InvalidToolMetadata(_)));
    assert_eq!(
        *bindings.lock().recover_poisoned(),
        [std::path::PathBuf::from("old-root")],
        "failed candidate assembly must not rebind the live capability Arc"
    );
}

#[test]
fn bundle_capabilities_are_agent_owned_allocation() {
    struct MarkerCap;
    impl Capability for MarkerCap {
        fn name(&self) -> &'static str {
            "marker-cap"
        }
    }

    let registry = Arc::new(Registry::new());
    capabilities_core::register_capability(&registry, |_| {
        Arc::new(MarkerCap) as Arc<dyn Capability>
    });

    let bundle = build_bundle(BundleOptions {
        model: Some("openai:test-model".parse().unwrap()),
        config: Some(Config::default()),
        registry: Some(registry),
        existing_capabilities: None,
        ..BundleOptions::default()
    })
    .expect("valid bundle");

    let bundle_set = bundle.capability_set();
    let agent_set = bundle.runner.capability_set();
    assert!(std::ptr::eq(
        bundle_set.as_slice().as_ptr(),
        agent_set.as_slice().as_ptr()
    ));
    assert_eq!(bundle.capability_count(), 1);
    assert_eq!(bundle_set.as_slice()[0].name(), "marker-cap");
}
