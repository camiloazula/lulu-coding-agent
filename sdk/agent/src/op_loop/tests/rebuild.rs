//! Session tests of a model swap and of rebuilding the bundle.

use capabilities_core::{Hooks, RecoverPoisonedLock};

use super::*;

#[tokio::test]
async fn model_swap_emits_context_usage_for_the_new_window() {
    let agent = test_agent();
    let (op_tx, mut event_rx, agent_task) = agent.start();
    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));
    let model_id: ModelRef = "openai:new-window-model".parse().unwrap();
    let mut cfg = config::Config::default();
    cfg.set_model_settings(
        &model_id,
        model::ModelSettings {
            context_window: Some(65_536),
            ..model::ModelSettings::default()
        },
    );
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();

    op_tx
        .send(AgentOp::SetModel {
            session_id: String::new(),
            model: model_id.clone(),
            cfg: Some(cfg),
            reply: reply_tx,
        })
        .await
        .expect("model swap op should send");

    assert_eq!(
        reply_rx
            .await
            .expect("model swap reply should arrive")
            .expect("model swap should succeed"),
        Some(model_id.clone())
    );
    let mut events = Vec::new();
    for _ in 0..2 {
        events.push(
            tokio::time::timeout(std::time::Duration::from_secs(2), event_rx.recv())
                .await
                .expect("context refresh should not wait for another turn")
                .expect("agent event channel should stay open"),
        );
    }
    let event = events.pop().expect("two events");
    // The switch is said first, with the model it replaced, for the trace.
    assert!(
        matches!(
            &events[0],
            AgentEvent::ModelChanged { is: Some(is), was }
                if *is == model_id && was.as_ref() != Some(is)
        ),
        "{events:?}"
    );
    assert!(matches!(
        event,
        AgentEvent::ContextUsage {
            window_tokens: 65_536,
            ..
        }
    ));

    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}

/// A selection names a provider by a free-form name, so a typo parses: the
/// swap is refused with the providers that exist, and the agent keeps its model.
#[tokio::test]
async fn a_swap_to_an_unconfigured_provider_is_refused_naming_the_configured_ones() {
    let agent = test_agent();
    let (op_tx, mut event_rx, agent_task) = agent.start();
    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::SetModel {
            session_id: String::new(),
            model: "opneai:gpt-5".parse().unwrap(),
            cfg: Some({
                let mut cfg = config::Config::default();
                cfg.provider_mut(&ProviderName::openai());
                cfg
            }),
            reply: reply_tx,
        })
        .await
        .expect("model swap op should send");
    let error = reply_rx
        .await
        .expect("a reply arrives")
        .expect_err("an unknown provider is refused")
        .to_string();
    assert!(error.contains("no provider named \"opneai\""), "{error}");
    assert!(
        error.contains("openai"),
        "the configured names are listed: {error}"
    );
    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}

// The former invalid-model-request test is gone. `AgentOp::SetModel` carries a
// `ModelRef`, so "", "openai:" and "model with spaces" cannot be sent to the
// agent at all — each is rejected by `ModelRef`'s parse at the frontend that
// accepted the text. A well-formed name no provider answers to parses, and is
// refused by `SetModel` itself (below). See `model::provider`'s parse tests.

// `rebuild_preserves_typed_model_resolution_error_details` is gone: a rebuild
// cannot fail on provider routing any more. `build_main_agent_options` takes an
// `Option<ModelRef>`; a provider the config does not know resolves to a handle
// that names the problem on every request (`providers::resolver::protocol_for`).

#[tokio::test]
async fn rebuild_awaits_shutdown_for_a_disabled_capability() {
    let shutdowns = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let capability: Arc<dyn capabilities_core::Capability> = Arc::new(ShutdownCountingCap {
        shutdowns: shutdowns.clone(),
    });
    let registry = Arc::new(capabilities_core::Registry::new());
    let registered = capability.clone();
    capabilities_core::register_capability(&registry, move |_| registered.clone());

    let mut initial = build_main_agent_options(
        Some("openai:test-model".parse().unwrap()),
        config::Config::default(),
        None,
    );
    initial.registry = Some(registry.clone());
    let bundle = build_bundle(initial).expect("initial capability bundle builds");
    let mut agent = Agent::new(bundle);

    let mut disabled = config::Config::default();
    disabled
        .capabilities
        .entry(capability.name().to_string())
        .or_default()
        .enabled = false;
    let mut replacement = build_main_agent_options(
        Some("openai:test-model".parse().unwrap()),
        disabled,
        Some(&agent.bundle),
    );
    replacement.registry = Some(registry);

    agent
        .rebuild_and_adopt(replacement, "test rebuild", "")
        .await
        .expect("disabling a capability rebuilds successfully");
    assert_eq!(shutdowns.load(std::sync::atomic::Ordering::SeqCst), 1);
}

struct BlockingConfigureCap {
    entered: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    release: Mutex<std::sync::mpsc::Receiver<()>>,
    shutdowns: Arc<std::sync::atomic::AtomicUsize>,
}

impl capabilities_core::Capability for BlockingConfigureCap {
    fn name(&self) -> &'static str {
        "blocking-configure"
    }

    fn kind(&self) -> capabilities_core::CapabilityKind {
        capabilities_core::CapabilityKind::Open
    }

    fn configure(&self, _cfg: &config::Config) {
        if let Some(entered) = self.entered.lock().recover_poisoned().take() {
            let _ = entered.send(());
        }
        let _ = self.release.lock().recover_poisoned().recv();
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            lifecycle: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl capabilities_core::Lifecycle for BlockingConfigureCap {
    async fn shutdown(&self, _reason: capabilities_core::SessionEndReason) {
        self.shutdowns
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[tokio::test]
async fn shutdown_joins_and_retires_an_in_progress_candidate_build() {
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let shutdowns = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let capability: Arc<dyn capabilities_core::Capability> = Arc::new(BlockingConfigureCap {
        entered: Mutex::new(Some(entered_tx)),
        release: Mutex::new(release_rx),
        shutdowns: shutdowns.clone(),
    });
    let registry = Arc::new(capabilities_core::Registry::new());
    let registered = capability.clone();
    capabilities_core::register_capability(&registry, move |_| registered.clone());

    let mut initial_cfg = config::Config::default();
    initial_cfg
        .capabilities
        .entry(capability.name().to_string())
        .or_default()
        .enabled = false;
    let mut initial = build_main_agent_options(
        Some("openai:test-model".parse().unwrap()),
        initial_cfg,
        None,
    );
    initial.registry = Some(registry);
    let agent = Agent::new(build_bundle(initial).expect("disabled initial bundle builds"));
    let (op_tx, mut event_rx, agent_task) = agent.start();
    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));

    let mut enabled_cfg = config::Config::default();
    enabled_cfg
        .capabilities
        .entry(capability.name().to_string())
        .or_default()
        .enabled = true;
    let (reply, _reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::ReloadConfig {
            session_id: String::new(),
            cfg: enabled_cfg,
            renames: Vec::new(),
            reply,
        })
        .await
        .expect("agent accepts candidate rebuild");
    entered_rx
        .await
        .expect("candidate configure reaches its barrier");

    agent_task.request_shutdown();
    release_tx.send(()).expect("release candidate configure");
    tokio::time::timeout(std::time::Duration::from_secs(2), agent_task)
        .await
        .expect("shutdown joins the build and candidate lifecycle")
        .expect("agent shutdown remains clean");

    assert_eq!(shutdowns.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// A reload that drops the selected model's provider (the user deleted it)
/// leaves the agent with no model, not with a handle that fails every turn
/// naming a provider that is gone; a reload that keeps it keeps the model.
#[tokio::test]
async fn a_reload_without_the_models_provider_leaves_no_model() {
    let groq = ProviderName::new("Groq").unwrap();
    let mut with_groq = config::Config {
        model: Some("Groq:llama".parse().unwrap()),
        ..config::Config::default()
    };
    with_groq.providers.insert(
        groq.clone(),
        config::schema::ProviderConfig {
            protocol: Some(model::BackendProtocol::OpenAi),
            base_url: Some("http://127.0.0.1:9/v1".to_string()),
            ..Default::default()
        },
    );
    let initial =
        build_main_agent_options(Some("Groq:llama".parse().unwrap()), with_groq.clone(), None);
    let agent = Agent::new(build_bundle(initial).expect("the initial bundle builds"));
    let (op_tx, mut event_rx, agent_task) = agent.start();
    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));

    let reload = |cfg: config::Config| {
        let op_tx = op_tx.clone();
        async move {
            let (reply, reply_rx) = tokio::sync::oneshot::channel();
            op_tx
                .send(AgentOp::ReloadConfig {
                    session_id: String::new(),
                    cfg,
                    renames: Vec::new(),
                    reply,
                })
                .await
                .expect("the agent takes the reload");
            reply_rx.await.expect("a reply arrives")
        }
    };

    // Another change keeps the selection.
    let kept = reload(with_groq.clone()).await.expect("the reload applies");
    assert_eq!(
        kept.map(|model| model.to_string()).as_deref(),
        Some("Groq:llama")
    );

    // Deleting its provider (and the model with it) leaves none.
    let mut without = with_groq;
    without.providers.remove(&groq);
    without.model = None;
    let after = reload(without).await.expect("the reload applies");
    assert_eq!(after, None, "no model, not the deleted provider's");

    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}

#[tokio::test]
async fn rebuild_distinguishes_unexpected_capability_panics() {
    let registry = Arc::new(capabilities_core::Registry::new());
    capabilities_core::register_capability(
        &registry,
        |_| -> Arc<dyn capabilities_core::Capability> {
            panic!("broken capability factory");
        },
    );
    let mut agent = test_agent();
    let mut options = build_main_agent_options(
        Some("openai:test-model".parse().unwrap()),
        config::Config::default(),
        None,
    );
    options.registry = Some(registry);

    let error = agent
        .rebuild_and_adopt(options, "failed to apply config change", "")
        .await
        .expect_err("capability panic must fail the rebuild task")
        .to_string();

    assert!(error.starts_with("agent build task failed unexpectedly: "));
    assert!(!error.starts_with("failed to apply config change: "));
    assert_eq!(agent.bundle.model_label(), "openai:test-model");
}
