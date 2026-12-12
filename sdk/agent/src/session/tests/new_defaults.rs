//! Session tests of defaults and tools that arrive after a session was built.

use super::*;

/// A saved default reaches new sessions only: a rebuild with another default
/// profile leaves a running session that never chose one where it was, says
/// so, and keeps the choice of one that did.
#[tokio::test]
async fn a_new_default_reaches_new_sessions_and_a_running_one_keeps_its_own() {
    let mut agent = test_agent();
    let was = config::Config::default().profile();
    let new = *config::Profile::ALL
        .iter()
        .find(|profile| **profile != was)
        .expect("another profile");
    let chosen = *config::Profile::ALL
        .iter()
        .find(|profile| **profile != was && **profile != new)
        .expect("a third profile");
    let states = agent.bundle.session_states();
    let _ = states.get("running");
    states
        .get("chose")
        .set_live_setting(capabilities_core::PROFILE_SETTING, chosen.as_str());

    let mut cfg = config::Config::default();
    cfg.set_profile(new);
    let opts = build_main_agent_options(
        Some("openai:test-model".parse().unwrap()),
        cfg,
        Some(&agent.bundle),
    );
    agent
        .rebuild_and_adopt(opts, "failed to apply config change", "")
        .await
        .expect("the rebuild applies");

    let profile = |session: &str| agent.bundle.session_setting(session, "profile");
    assert_eq!(
        profile("running"),
        Some(was.as_str()),
        "kept what it ran at"
    );
    assert_eq!(profile("chose"), Some(chosen.as_str()), "its own choice");
    assert_eq!(
        profile("new"),
        Some(new.as_str()),
        "a new session: the new default"
    );
    let kept: Vec<_> = agent
        .after_rebuild
        .iter()
        .map(|event| match event {
            AgentEvent::SessionSettingKept {
                session_id,
                name,
                value,
                provider,
            } => (
                session_id.as_str(),
                name.as_str(),
                value.as_str(),
                provider.clone(),
            ),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(kept, [("running", "profile", was.as_str(), None)]);
}

/// A capability whose tools are found after the bundle is built, as an MCP
/// server's are: `late` is empty until a test publishes some and moves the
/// generation.
struct LateToolsCap {
    late: Arc<Mutex<Vec<String>>>,
    generation: Arc<AtomicU64>,
    /// How many bundle builds configured it: one per build.
    builds: Arc<AtomicU64>,
}

impl LateToolsCap {
    fn publish(late: &Mutex<Vec<String>>, generation: &AtomicU64, name: &str) {
        late.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(name.to_string());
        generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[async_trait::async_trait]
impl capabilities_core::Capability for LateToolsCap {
    fn name(&self) -> &'static str {
        "late-tools"
    }

    fn tools(&self) -> Vec<model::Tool<capabilities_core::CapabilityContext>> {
        self.late
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|name| {
                model::Tool::from_def(
                    model::ToolDef::new(
                        name.clone(),
                        "A tool found late.",
                        serde_json::json!({"type": "object", "properties": {}}),
                    )
                    .deferred(),
                    |_ctx, _args| async { Ok("done".to_string()) },
                )
            })
            .collect()
    }

    fn tools_generation(&self) -> u64 {
        self.generation.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn configure(&self, _cfg: &config::Config) {
        self.builds
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// A model that answers every request with a line and records the names of the
/// tools the request carried. `on_first` runs while the first request is in
/// flight.
struct ToolRecordingModel {
    seen: Arc<Mutex<Vec<Vec<String>>>>,
    on_first: Box<dyn Fn() + Send + Sync>,
}

#[async_trait::async_trait]
impl model::Model for ToolRecordingModel {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "tool-recording-model"
    }

    async fn complete(
        &self,
        _req: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Err(model::ModelError::request("streamed only"))
    }

    fn stream(&self, req: model::CompletionRequest) -> model::BoxStream {
        let first = {
            let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
            seen.push(req.tools.iter().map(|tool| tool.name.clone()).collect());
            seen.len() == 1
        };
        if first {
            (self.on_first)();
        }
        Box::pin(futures::stream::iter(vec![
            Ok(model::StreamEvent::TextDelta("ok".to_string())),
            Ok(model::StreamEvent::Done {
                usage: model::Usage::default(),
                stop: Some(model::StopReason::EndTurn),
            }),
        ]))
    }
}

async fn chat_until_idle(
    op_tx: &mpsc::Sender<AgentOp>,
    event_rx: &mut mpsc::Receiver<AgentEvent>,
    text: &str,
) {
    op_tx
        .send(AgentOp::Chat {
            session_id: String::new(),
            text: text.to_string(),
            images: Vec::new(),
        })
        .await
        .expect("agent accepts the turn");
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while let Some(event) = event_rx.recv().await {
            if matches!(event, AgentEvent::TurnIdle) {
                return;
            }
        }
        panic!("the agent ended before the turn went idle");
    })
    .await
    .expect("the turn settles");
}

/// Tools a capability finds after the bundle was built (every MCP server's, as
/// discovery runs in the background) reach the next request, with no other
/// rebuild. The turn that was in flight when they were found keeps the list it
/// started with.
#[tokio::test]
async fn tools_found_after_the_build_reach_the_next_turn_not_the_one_in_flight() {
    let late = Arc::new(Mutex::new(Vec::<String>::new()));
    let generation = Arc::new(AtomicU64::new(0));
    let builds = Arc::new(AtomicU64::new(0));
    let seen = Arc::new(Mutex::new(Vec::<Vec<String>>::new()));
    let model = Arc::new(ToolRecordingModel {
        seen: seen.clone(),
        on_first: {
            let late = late.clone();
            let generation = generation.clone();
            Box::new(move || {
                LateToolsCap::publish(&late, &generation, "mcp__lulu-chrome__navigate_page");
            })
        },
    });
    let registry = Arc::new(capabilities_core::Registry::new());
    {
        let (late, generation, builds) = (late.clone(), generation.clone(), builds.clone());
        capabilities_core::register_capability(&registry, move |_| {
            Arc::new(LateToolsCap {
                late: late.clone(),
                generation: generation.clone(),
                builds: builds.clone(),
            })
        });
    }
    let mut opts = build_main_agent_options(None, config::Config::default(), None);
    opts.model_impl = Some(model);
    opts.registry = Some(registry);
    let bundle = build_agent(opts).expect("valid test bundle");
    assert!(!bundle.tools_are_stale());
    let (op_tx, mut event_rx, agent_task) = Agent::new(bundle).start();
    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));

    let builds_now = || builds.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(builds_now(), 1);
    // The first turn finds a tool while its request is in flight.
    chat_until_idle(&op_tx, &mut event_rx, "first").await;
    assert_eq!(builds_now(), 1, "nothing was stale before the first turn");
    // The second starts, finds the list out of date, and rebuilds first.
    chat_until_idle(&op_tx, &mut event_rx, "second").await;
    assert_eq!(builds_now(), 2, "one rebuild for the tool found");
    // The third finds nothing new and does not rebuild again.
    chat_until_idle(&op_tx, &mut event_rx, "third").await;
    assert_eq!(builds_now(), 2, "no rebuild while nothing changed");

    let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert_eq!(seen.len(), 3, "{seen:?}");
    let navigate = "mcp__lulu-chrome__navigate_page".to_string();
    assert!(!seen[0].contains(&navigate), "in flight: {:?}", seen[0]);
    assert!(seen[1].contains(&navigate), "next turn: {:?}", seen[1]);
    assert!(seen[2].contains(&navigate), "after: {:?}", seen[2]);

    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}
