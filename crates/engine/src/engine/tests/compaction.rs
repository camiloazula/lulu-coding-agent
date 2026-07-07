use super::*;

/// A compactor that deterministically shrinks any history to its first two
/// messages — lets us assert auto-compaction ran without a real model call.
struct ShrinkCompactor;
#[async_trait::async_trait]
impl Compactor for ShrinkCompactor {
    async fn compact(&self, messages: Vec<Message>, _model: Arc<dyn model::Model>) -> Vec<Message> {
        messages.into_iter().take(2).collect()
    }
}
struct TestCompactionCap;
#[async_trait::async_trait]
impl capabilities_core::Capability for TestCompactionCap {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "test-compaction"
    }
    fn compactor(&self) -> Option<Arc<dyn Compactor>> {
        Some(Arc::new(ShrinkCompactor))
    }
}

struct BloatedCompactor;
#[async_trait::async_trait]
impl Compactor for BloatedCompactor {
    async fn compact(
        &self,
        _messages: Vec<Message>,
        _model: Arc<dyn model::Model>,
    ) -> Vec<Message> {
        vec![Message::assistant_text("x".repeat(20_000))]
    }
}
struct TestBloatedCompactionCap;
#[async_trait::async_trait]
impl capabilities_core::Capability for TestBloatedCompactionCap {
    fn name(&self) -> &'static str {
        "test-bloated-compaction"
    }
    fn compactor(&self) -> Option<Arc<dyn Compactor>> {
        Some(Arc::new(BloatedCompactor))
    }
}

/// Over the trigger threshold, a settled turn auto-compacts: `run_compaction`
/// applies the contributed compactor, shrinks `self.messages`, and emits a
/// `Compacted` event — the same path the manual `/compact` op drives.
#[tokio::test]
async fn auto_compaction_runs_when_over_threshold() {
    let registry = Arc::new(capabilities_core::Registry::new());
    capabilities_core::register_capability_in(&registry, |_cfg| {
        Arc::new(TestCompactionCap) as Arc<dyn capabilities_core::Capability>
    });
    // A tiny window forces the conversation over the trigger fraction.
    let mut engine = test_engine_with_window_and_registry(1, Some(registry));
    engine.messages = (0..8).map(|i| Message::user(format!("m{i}"))).collect();
    assert!(
        engine.should_auto_compact().await,
        "8 messages over a 1-token window must be over threshold"
    );

    let (_op_tx, mut op_rx) = mpsc::channel::<EngineOp>(4);
    let (event_tx, mut event_rx) = mpsc::channel::<EngineEvent>(16);
    let outcome = engine.run_compaction(&mut op_rx, &event_tx).await;

    assert!(matches!(outcome, CompactOutcome::Applied { .. }));
    assert_eq!(engine.messages.len(), 2, "ShrinkCompactor reduces to 2");
    let mut saw_compacted = false;
    while let Ok(ev) = event_rx.try_recv() {
        if matches!(ev, EngineEvent::Compacted { .. }) {
            saw_compacted = true;
        }
    }
    assert!(saw_compacted, "a Compacted event must be emitted");

    // Below threshold (huge window) it must NOT trigger.
    let mut huge = test_engine_with_window(10_000_000);
    huge.messages = (0..8).map(|i| Message::user(format!("m{i}"))).collect();
    assert!(
        !huge.should_auto_compact().await,
        "8 small messages under a 10M window must be under threshold"
    );
}

#[tokio::test]
async fn compaction_rejects_smaller_message_count_when_tokens_grow() {
    let mut cfg = config::Config::default();
    cfg.set_model_settings(
        "openai:test-model",
        model::ModelSettings {
            context_window: Some(100_000),
            ..model::ModelSettings::default()
        },
    );
    let registry = Arc::new(capabilities_core::Registry::new());
    capabilities_core::register_capability_in(&registry, |_cfg| {
        Arc::new(TestBloatedCompactionCap) as Arc<dyn capabilities_core::Capability>
    });
    let mut opts = build_main_agent_options("openai:test-model".into(), cfg, None);
    opts.registry = Some(registry);
    let bundle = build_agent(opts);
    let mut engine = Engine::new(bundle);
    engine.messages = vec![
        Message::user("short"),
        Message::assistant_text("ok"),
        Message::user("short again"),
        Message::assistant_text("ok"),
    ];
    let original = engine.messages.clone();

    let (_op_tx, mut op_rx) = mpsc::channel::<EngineOp>(4);
    let (event_tx, _event_rx) = mpsc::channel::<EngineEvent>(16);
    let outcome = engine.run_compaction(&mut op_rx, &event_tx).await;

    assert!(
        matches!(outcome, CompactOutcome::Failed { .. }),
        "token growth must reject compaction even when message count shrinks"
    );
    assert_eq!(engine.messages.len(), original.len());
    assert_eq!(
        model::estimate::history_tokens(&engine.messages),
        model::estimate::history_tokens(&original)
    );
}
