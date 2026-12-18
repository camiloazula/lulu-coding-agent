//! The words of one failing reply of each op that answers with an error, as
//! the op sends them, and of a turn whose run defers its calls: whatever type
//! carries the failure, a frontend shows these words.

use super::live_settings::{text, write_call, ScriptedTurns, SeenEfforts, SeenRequests};
use super::*;

/// What `op` built around a fresh reply sends back, its error as the words a
/// frontend shows.
async fn ask<T, E: std::fmt::Display>(
    op_tx: &mpsc::Sender<AgentOp>,
    op: impl FnOnce(tokio::sync::oneshot::Sender<Result<T, E>>) -> AgentOp,
) -> Result<T, String> {
    let (reply, answer) = tokio::sync::oneshot::channel();
    op_tx.send(op(reply)).await.unwrap();
    answer.await.unwrap().map_err(|error| error.to_string())
}

#[tokio::test]
async fn an_agent_with_no_memory_says_so_when_asked_for_an_id_or_a_compaction() {
    let (op_tx, _event_rx, agent_task) = test_agent().start();
    let reserved = ask(&op_tx, |reply| AgentOp::ReserveSessionId {
        cwd: ".".to_string(),
        reply,
    })
    .await;
    let compacted = ask(&op_tx, |reply| AgentOp::Compact {
        session_id: "20260101-none".to_string(),
        reply,
    })
    .await;
    assert_eq!(
        reserved,
        Err("session memory is unavailable: no memory capability is loaded".to_string())
    );
    assert_eq!(
        compacted,
        Err("compaction is unavailable: no compaction capability is loaded".to_string())
    );
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

#[tokio::test]
async fn a_model_on_no_provider_is_refused() {
    let (op_tx, _event_rx, agent_task) = test_agent().start();
    let model: ModelRef = "nowhere:some-model".parse().unwrap();
    let set = ask(&op_tx, |reply| AgentOp::SetModel {
        model,
        cfg: None,
        session_id: String::new(),
        reply,
    })
    .await;
    assert_eq!(
        set,
        Err(r#"no provider named "nowhere" is configured (configured: )"#.to_string())
    );
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

#[tokio::test]
async fn an_unknown_verb_and_thinking_with_no_off_switch_are_refused() {
    let (op_tx, _event_rx, agent_task) = test_agent().start();
    let slash = ask(&op_tx, |reply| AgentOp::Slash {
        session_id: String::new(),
        verb: "nonsense".to_string(),
        arg: String::new(),
        reply,
    })
    .await;
    let setting = ask(&op_tx, |reply| AgentOp::SetSessionSetting {
        session_id: String::new(),
        name: crate::THINKING_SETTING.to_string(),
        value: "off".to_string(),
        reply,
    })
    .await;
    assert!(
        matches!(&slash, Err(words) if words == "Unknown command: /nonsense"),
        "{slash:?}"
    );
    assert_eq!(
        setting,
        Err(
            "This engine has no independent thinking switch: lulu has not detected it yet or \
             has no recorded off switch for it. Use /effort to set how much it reasons."
                .to_string()
        )
    );
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

#[tokio::test]
async fn a_session_that_is_gone_or_open_elsewhere_is_not_loaded() {
    let workspace = WorkspaceGuard::new("failed-loads");
    let (agent, _store) = workspace.agent_with_memory("ok", 128_000);
    // Another lulu process on the same store saved it and holds it.
    let other = workspace.memory().session_memory();
    let held = "20260101-held-elsewhere";
    other
        .save_transcript(held, &[Message::user("hi")], "text-test-model", ".")
        .await
        .unwrap();
    other
        .hold_session(held)
        .await
        .expect("the other process holds it");
    let (op_tx, _event_rx, agent_task) = agent.start();
    let gone = ask(&op_tx, |reply| AgentOp::LoadSession {
        session_id: "20260101-never-saved".to_string(),
        reply,
    })
    .await;
    let elsewhere = ask(&op_tx, |reply| AgentOp::LoadSession {
        session_id: held.to_string(),
        reply,
    })
    .await;
    assert_eq!(
        gone,
        Err("session not found: 20260101-never-saved".to_string())
    );
    assert_eq!(
        elsewhere,
        Err("This session is open in another lulu window or editor.".to_string())
    );
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

/// Keeps history, as a second capability enabled beside it also does: two
/// owners of one singleton resource fail a build.
struct HistoryKeeper(&'static str);

impl capabilities_core::Capability for HistoryKeeper {
    fn name(&self) -> &'static str {
        self.0
    }

    fn provide(&self, out: &mut capabilities_core::Provided) {
        out.provide::<dyn capabilities_core::HistoryMaintainer>(Arc::new(KeepsHistory));
    }
}

struct KeepsHistory;

#[async_trait::async_trait]
impl capabilities_core::HistoryMaintainer for KeepsHistory {
    async fn maintain(
        &self,
        _ctx: &capabilities_core::HistoryMaintenanceContext,
    ) -> capabilities_core::HistoryMaintenanceOutcome {
        capabilities_core::HistoryMaintenanceOutcome::Unchanged
    }
}

/// A config that enables both keepers (`enabled`) or neither.
fn keepers(enabled: bool) -> config::Config {
    let mut cfg = config::Config::default();
    for name in ["keeper-a", "keeper-b"] {
        cfg.capabilities
            .entry(name.to_string())
            .or_default()
            .enabled = enabled;
    }
    cfg
}

/// An agent whose registry holds both keepers, built with neither enabled.
fn agent_with_keepers() -> Agent {
    let registry = Arc::new(capabilities_core::Registry::new());
    for name in ["keeper-a", "keeper-b"] {
        capabilities_core::register_capability(
            &registry,
            move |_| -> Arc<dyn capabilities_core::Capability> { Arc::new(HistoryKeeper(name)) },
        );
    }
    let mut options = build_main_agent_options(
        Some("openai:test-model".parse().unwrap()),
        keepers(false),
        None,
    );
    options.registry = Some(registry);
    Agent::new(build_bundle(options).expect("neither keeper is enabled"))
}

#[tokio::test]
async fn a_reload_or_a_model_whose_build_fails_says_which_it_was() {
    let collision = "singleton capability resource 'history_maintainer' is provided by both \
                     'keeper-a' and 'keeper-b'; make the providers mutually exclusive with a slot";
    let (op_tx, _event_rx, agent_task) = agent_with_keepers().start();
    let reloaded = ask(&op_tx, |reply| AgentOp::ReloadConfig {
        session_id: String::new(),
        cfg: keepers(true),
        renames: Vec::new(),
        reply,
    })
    .await;
    let set = ask(&op_tx, |reply| AgentOp::SetModel {
        model: "openai:other-model".parse().unwrap(),
        cfg: Some(keepers(true)),
        session_id: String::new(),
        reply,
    })
    .await;
    assert_eq!(
        reloaded,
        Err(format!("failed to apply config change: {collision}"))
    );
    assert_eq!(
        set,
        Err(format!("failed to build agent for that model: {collision}"))
    );
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

/// A bundle whose writable `save` tool the permission capability asks about
/// in the manual mode, on a model that calls it once.
fn asking_bundle() -> AgentBundle {
    let model = ScriptedTurns {
        turns: Mutex::new(vec![write_call("c1"), text("never read")].into()),
        efforts: SeenEfforts::default(),
        requests: SeenRequests::default(),
    };
    let save = model::Tool::from_def(
        model::ToolDef::new(
            "save",
            "saves",
            serde_json::json!({"type": "object", "properties": {}}),
        ),
        |_ctx: crate::CapabilityContext, _args: serde_json::Value| async {
            Ok::<String, String>(r#"{"code":"ok"}"#.to_string())
        },
    );
    let mut cfg = config::Config::default();
    capability_permission::PermissionConfigExt::set_permission_mode(&mut cfg, "manual");
    let permission = capability_permission::PermissionCapability::default();
    capabilities_core::Capability::configure(&permission, &cfg);
    let runner = Arc::new(
        crate::Runner::<crate::CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(save)
            .capabilities(vec![Arc::new(permission)])
            .build()
            .expect("test agent has a model"),
    );
    AgentBundle::new(
        runner,
        Arc::new(config::Config::default()),
        Some(ModelRef::new(ProviderName::openai(), "scripted-turns")),
        None,
        test_workspace_dirs(),
    )
    .expect("a valid bundle")
}

/// A turn whose run defers its calls for a decision fails on the inline
/// route, saying how many calls were deferred and why they cannot resume.
#[tokio::test]
async fn a_turn_whose_run_defers_says_it_cannot_resume_the_calls() {
    let task = turn_task::TurnTask {
        bundle: Arc::new(asking_bundle()),
        request: crate::TurnRequest {
            session_id: String::new(),
            run_id: crate::bundle::tool_offload::new_run_id(),
            text: "save it".to_string(),
            images: Vec::new(),
            approval: Arc::new(capabilities_core::DeferredApproval),
            cleanup_tracker: capabilities_core::AsyncCleanupTracker::default(),
            retry: false,
        },
        questions: None,
    };
    let (event_tx, _event_rx) = mpsc::channel(256);
    let error = match task.run(event_tx).await {
        Ok(_) => panic!("the run deferred its call"),
        Err(error) => error.to_string(),
    };
    assert_eq!(
        error,
        "the run deferred 1 tool call(s) for a decision; this frontend answers approvals \
         inline and cannot resume them"
    );
}
