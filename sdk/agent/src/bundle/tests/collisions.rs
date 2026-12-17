//! Tests of tool-name and resource collisions when an agent is built.

use capabilities_core::RecoverPoisonedLock;

use super::*;

/// One handler per canonical name, or none: an owner's alias serves it; with
/// no owner (or no plugins capability) an alias from before is withheld, so
/// there is no `web_search` and no name collision.
#[test]
fn ownership_decides_which_tool_serves_a_canonical_name() {
    let owned = [CanonicalTool::WebSearch];
    let none = BTreeSet::new();
    let check = |name, owned: Option<&[CanonicalTool]>| withheld_by_ownership(name, owned, &none);
    assert!(!check("web_search", Some(&owned)));
    assert!(check("web_search", Some(&[])));
    assert!(check("web_search", None));
    // A name that is not canonical is never withheld here.
    assert!(!check("web_fetch", Some(&owned)));
    assert!(!check("web_fetch", None));

    // Switched off by the config: nobody serves the name, with or
    // without a plugins capability, owner or not.
    let off = BTreeSet::from([CanonicalTool::WebSearch]);
    for owned in [None, Some(&[][..]), Some(&owned[..])] {
        assert!(withheld_by_ownership("web_search", owned, &off));
    }
    assert!(!withheld_by_ownership("web_fetch", None, &off));
}
struct CollisionCodeIntelligence;

#[async_trait::async_trait]
impl CodeIntelligence for CollisionCodeIntelligence {
    async fn repo_map(
        &self,
        _request: RepoMapRequest,
    ) -> Result<serde_json::Value, model::ToolFault> {
        Err("unused in singleton collision test".into())
    }

    async fn detect_languages(
        &self,
        _request: DetectLanguagesRequest,
    ) -> Result<serde_json::Value, model::ToolFault> {
        Err("unused in singleton collision test".into())
    }

    async fn ast_search(
        &self,
        _request: AstSearchRequest,
    ) -> Result<serde_json::Value, model::ToolFault> {
        Err("unused in singleton collision test".into())
    }
}

struct CollisionHistoryMaintainer;

#[async_trait::async_trait]
impl HistoryMaintainer for CollisionHistoryMaintainer {
    async fn maintain(&self, _ctx: &HistoryMaintenanceContext) -> HistoryMaintenanceOutcome {
        HistoryMaintenanceOutcome::Unchanged
    }
}

struct CodeProviderCap(&'static str);

impl Capability for CodeProviderCap {
    fn name(&self) -> &'static str {
        self.0
    }

    fn provide(&self, out: &mut Provided) {
        out.provide::<dyn CodeIntelligence>(Arc::new(CollisionCodeIntelligence));
    }
}

struct HistoryProviderCap(&'static str);

impl Capability for HistoryProviderCap {
    fn name(&self) -> &'static str {
        self.0
    }

    fn provide(&self, out: &mut Provided) {
        out.provide::<dyn HistoryMaintainer>(Arc::new(CollisionHistoryMaintainer));
    }
}

fn assert_singleton_collision(
    error: BundleBuildError,
    expected_resource: &'static str,
    expected_first: &str,
    expected_second: &str,
) {
    assert!(matches!(
        error,
        BundleBuildError::SingletonResourceCollision {
            resource,
            first_capability,
            second_capability,
        } if resource == expected_resource
            && first_capability == expected_first
            && second_capability == expected_second
    ));
}

fn test_agent(capabilities: Vec<Arc<dyn Capability>>) -> Arc<Runner<CapabilityContext, String>> {
    let config = Config::default();
    let model = resolve_model(&"openai:test-model".parse().unwrap(), &config);
    Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(model)
            .capabilities(capabilities)
            .build()
            .expect("test agent builds"),
    )
}

/// The tool-name collision detector returns the clashing name + both owners
/// when two coexisting capabilities declare the same tool, and `None` when
/// every name is unique. The assembly-time check turns the same collision
/// into a typed build error.
#[test]
fn find_tool_name_collision_flags_duplicates_only() {
    let unique = [
        ("read".to_string(), "io-local".to_string()),
        ("web_fetch".to_string(), "web-fetch-direct".to_string()),
    ];
    assert!(find_tool_name_collision(&unique).is_none());

    let clash = [
        ("read".to_string(), "io-local".to_string()),
        ("read".to_string(), "rogue-cap".to_string()),
    ];
    let (name, first, second) = find_tool_name_collision(&clash).expect("collision detected");
    assert_eq!(name, "read");
    assert_eq!(first, "io-local");
    assert_eq!(second, "rogue-cap");

    let error = ensure_unique_tool_names(&clash).expect_err("collision must fail assembly");
    assert!(matches!(
        error,
        BundleBuildError::ToolNameCollision {
            tool_name,
            first_capability,
            second_capability
        } if tool_name == "read"
            && first_capability == "io-local"
            && second_capability == "rogue-cap"
    ));
}

#[test]
fn singleton_resource_collision_names_both_providers() {
    ensure_singleton_resource("workspace_dirs", ["io-local", "io-remote"])
        .expect_err("two providers must be rejected");
    let error = ensure_singleton_resource("history_maintainer", ["compact-a", "compact-b"])
        .expect_err("two maintainers must be rejected");
    assert!(matches!(
        error,
        BundleBuildError::SingletonResourceCollision {
            resource: "history_maintainer",
            first_capability,
            second_capability,
        } if first_capability == "compact-a" && second_capability == "compact-b"
    ));
    ensure_singleton_resource("code_intelligence", std::iter::empty())
        .expect("an absent optional provider is valid");
    ensure_singleton_resource("code_intelligence", ["io-local"]).expect("one provider is valid");
}

#[test]
fn build_agent_rejects_ambiguous_workspace_providers() {
    struct WorkspaceCap(&'static str);

    impl Capability for WorkspaceCap {
        fn name(&self) -> &'static str {
            self.0
        }

        fn provide(&self, out: &mut Provided) {
            out.provide::<WorkspaceDirs>(vec![std::path::PathBuf::from(self.0)]);
        }
    }

    let registry = Arc::new(Registry::new());
    capabilities_core::register_capability(&registry, |_| {
        Arc::new(WorkspaceCap("workspace-a")) as Arc<dyn Capability>
    });
    capabilities_core::register_capability(&registry, |_| {
        Arc::new(WorkspaceCap("workspace-b")) as Arc<dyn Capability>
    });

    let error = build_bundle(BundleOptions {
        model: Some("openai:test-model".parse().unwrap()),
        config: Some(Config::default()),
        registry: Some(registry),
        existing_capabilities: None,
        ..BundleOptions::default()
    })
    .err()
    .expect("ambiguous workspace providers must fail assembly");

    assert!(matches!(
        error,
        BundleBuildError::SingletonResourceCollision {
            resource: "workspace_dirs",
            first_capability,
            second_capability,
        } if first_capability == "workspace-a" && second_capability == "workspace-b"
    ));
}

#[test]
fn build_agent_rejects_ambiguous_code_intelligence_providers() {
    let registry = Arc::new(Registry::new());
    capabilities_core::register_capability(&registry, |_| {
        Arc::new(CodeProviderCap("code-a")) as Arc<dyn Capability>
    });
    capabilities_core::register_capability(&registry, |_| {
        Arc::new(CodeProviderCap("code-b")) as Arc<dyn Capability>
    });

    let error = build_bundle(BundleOptions {
        model: Some("openai:test-model".parse().unwrap()),
        config: Some(Config::default()),
        registry: Some(registry),
        existing_capabilities: None,
        ..BundleOptions::default()
    })
    .err()
    .expect("ambiguous code-intelligence providers must fail assembly");

    assert_singleton_collision(error, "code_intelligence", "code-a", "code-b");
}

#[test]
fn build_agent_rejects_ambiguous_history_maintainers() {
    let registry = Arc::new(Registry::new());
    capabilities_core::register_capability(&registry, |_| {
        Arc::new(HistoryProviderCap("history-a")) as Arc<dyn Capability>
    });
    capabilities_core::register_capability(&registry, |_| {
        Arc::new(HistoryProviderCap("history-b")) as Arc<dyn Capability>
    });

    let error = build_bundle(BundleOptions {
        model: Some("openai:test-model".parse().unwrap()),
        config: Some(Config::default()),
        registry: Some(registry),
        existing_capabilities: None,
        ..BundleOptions::default()
    })
    .err()
    .expect("ambiguous history maintainers must fail assembly");

    assert_singleton_collision(error, "history_maintainer", "history-a", "history-b");
}

#[test]
fn agent_bundle_new_rejects_ambiguous_capability_resources() {
    let code_agent = test_agent(vec![
        Arc::new(CodeProviderCap("code-a")),
        Arc::new(CodeProviderCap("code-b")),
    ]);
    let code_error = AgentBundle::new(
        code_agent,
        Arc::new(Config::default()),
        Some("openai:test-model".parse().unwrap()),
        None,
        Vec::new(),
    )
    .err()
    .expect("public bundle constructor must reject ambiguous code providers");
    assert_singleton_collision(code_error, "code_intelligence", "code-a", "code-b");

    let history_agent = test_agent(vec![
        Arc::new(HistoryProviderCap("history-a")),
        Arc::new(HistoryProviderCap("history-b")),
    ]);
    let history_error = AgentBundle::new(
        history_agent,
        Arc::new(Config::default()),
        Some("openai:test-model".parse().unwrap()),
        None,
        Vec::new(),
    )
    .err()
    .expect("public bundle constructor must reject ambiguous history maintainers");
    assert_singleton_collision(
        history_error,
        "history_maintainer",
        "history-a",
        "history-b",
    );
}

#[test]
fn build_agent_rejects_ambiguous_session_memory_and_binds_the_sole_one() {
    struct MemoryCap(&'static str, Arc<dyn SessionMemory>);

    impl Capability for MemoryCap {
        fn name(&self) -> &'static str {
            self.0
        }

        fn provide(&self, out: &mut Provided) {
            out.provide::<dyn SessionMemory>(self.1.clone());
        }
    }

    struct Probe(Arc<Mutex<bool>>);

    impl Capability for Probe {
        fn name(&self) -> &'static str {
            "memory-probe"
        }

        fn bind_resources(&self, resources: &CapabilityResources) {
            *self.0.lock().recover_poisoned() = resources.get::<dyn SessionMemory>().is_some();
        }
    }

    let home = tempfile::TempDir::new().unwrap();
    let memory: Arc<dyn SessionMemory> =
        Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf()));
    let registry = Arc::new(Registry::new());
    let first = memory.clone();
    capabilities_core::register_capability(&registry, move |_| {
        Arc::new(MemoryCap("memory-a", first.clone())) as Arc<dyn Capability>
    });
    let bound = Arc::new(Mutex::new(false));
    let probe_bound = bound.clone();
    capabilities_core::register_capability(&registry, move |_| {
        Arc::new(Probe(probe_bound.clone())) as Arc<dyn Capability>
    });
    let bundle = build_bundle(BundleOptions {
        model: Some("openai:test-model".parse().unwrap()),
        config: Some(Config::default()),
        registry: Some(registry.clone()),
        existing_capabilities: None,
        ..BundleOptions::default()
    })
    .expect("one memory provider is valid");
    assert!(bundle.session_memory().is_some());
    assert!(*bound.lock().recover_poisoned());

    let second = memory.clone();
    capabilities_core::register_capability(&registry, move |_| {
        Arc::new(MemoryCap("memory-b", second.clone())) as Arc<dyn Capability>
    });
    let error = build_bundle(BundleOptions {
        model: Some("openai:test-model".parse().unwrap()),
        config: Some(Config::default()),
        registry: Some(registry),
        existing_capabilities: None,
        ..BundleOptions::default()
    })
    .err()
    .expect("two memory providers must fail assembly");
    assert_singleton_collision(error, "session_memory", "memory-a", "memory-b");
}

#[test]
fn invalid_tool_metadata_is_a_typed_build_error() {
    let invalid = Tool::from_def(
        model::ToolDef::new(
            "bad_tool",
            "",
            serde_json::json!({"type": "object", "properties": {}}),
        ),
        |_ctx: CapabilityContext, _args| async { Ok::<_, String>("{}".to_string()) },
    );

    let error = ensure_tool_metadata(&[invalid]).expect_err("empty description must fail");
    assert!(matches!(
        error,
        BundleBuildError::InvalidToolMetadata(problem)
            if problem.to_string().contains("bad_tool")
                && problem.to_string().contains("empty description")
    ));
}
