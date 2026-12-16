//! The input limit learned from a server out of memory, at the session: the
//! problem says what lulu will do and how to make it last, and a model switch
//! forgets the limit.

use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::Duration;

use capabilities_core::RecoverPoisonedLock;
use model::{Limit, LimitSource, Model as _};

use super::*;

/// A server that answers until it is `full`, then runs out of memory on
/// every request, keeping the input limit the run teaches it.
struct OutOfMemory {
    learned: Mutex<Option<usize>>,
    full: AtomicBool,
}

#[async_trait::async_trait]
impl model::Model for OutOfMemory {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "out-of-memory"
    }

    fn limits(&self) -> model::ModelLimits {
        let mut limits = model::ModelLimits::with_window(32_768, LimitSource::Engine);
        limits.input = self
            .learned
            .lock()
            .recover_poisoned()
            .map(|tokens| Limit::new(tokens, LimitSource::Memory));
        limits
    }

    fn memory_limit(&self, tokens: Option<usize>) {
        *self.learned.lock().recover_poisoned() = tokens;
    }

    async fn complete(
        &self,
        _request: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Err(Self::refusal())
    }

    fn stream(&self, _request: model::CompletionRequest) -> model::BoxStream {
        if !self.full.load(SeqCst) {
            return Box::pin(futures::stream::iter(vec![
                Ok(model::StreamEvent::TextDelta("ok".into())),
                Ok(model::StreamEvent::Done {
                    usage: model::Usage::default(),
                    stop: Some(model::StopReason::EndTurn),
                }),
            ]));
        }
        Box::pin(futures::stream::iter(vec![Err(Self::refusal())]))
    }
}

impl OutOfMemory {
    fn new(full: bool) -> Self {
        Self {
            learned: Mutex::new(None),
            full: AtomicBool::new(full),
        }
    }

    fn refusal() -> model::ModelError {
        model::ModelError::ServerOutOfMemory {
            status: 500,
            message: "Insufficient memory for the KV cache.".to_string(),
        }
    }
}

/// The problem's cause is the server's words, then what lulu learned from
/// them and how to make it last, the same for every frontend. The refused
/// request carries a long conversation, so it can be kept smaller.
#[tokio::test]
async fn an_out_of_memory_problem_says_the_limit_lulu_keeps() {
    let workspace = WorkspaceGuard::new("memory-limit-learned");
    let model = Arc::new(OutOfMemory::new(false));
    let agent = test_agent_with_model_and_capabilities(
        model.clone(),
        vec![workspace.root.clone()],
        vec![workspace.memory()],
    );
    let (op_tx, mut event_rx, agent_task) = agent.start();
    let (reply, id) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::ReserveSessionId {
            cwd: workspace.root.to_string_lossy().to_string(),
            reply,
        })
        .await
        .unwrap();
    let id = id.await.unwrap().expect("memory reserves an id");
    for (text, last) in [
        ("paste ".repeat(10_000), false),
        ("hello".to_string(), true),
    ] {
        op_tx
            .send(AgentOp::Chat {
                session_id: id.clone(),
                text,
                images: Vec::new(),
            })
            .await
            .unwrap();
        if !last {
            while !matches!(event_rx.recv().await, Some(AgentEvent::TurnIdle) | None) {}
            model.full.store(true, SeqCst);
        }
    }
    let message = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(AgentEvent::Error {
                source: AgentErrorSource::OutOfMemory,
                message,
            }) = event_rx.recv().await
            {
                return message;
            }
        }
    })
    .await
    .expect("the turn fails out of memory");
    let learned = model.limits().input.expect("a limit is learned").tokens;
    assert_eq!(
        message,
        format!(
            "Insufficient memory for the KV cache; {}",
            crate::present::memory_limit_learned(learned)
        )
    );

    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}

/// A model switch forgets the limit learned for the model it replaces.
#[tokio::test]
async fn a_model_switch_forgets_the_learned_limit() {
    let before: ModelRef = "openai:memory-switch-before".parse().unwrap();
    let cfg = config::Config::default();
    let agent = Agent::new(
        build_bundle(build_main_agent_options(
            Some(before.clone()),
            cfg.clone(),
            None,
        ))
        .expect("bundle"),
    );
    let learned = || providers::model_limits(&before, &cfg).input;
    providers::resolve_model(&before, &cfg).memory_limit(Some(9_000));
    assert_eq!(learned(), Some(Limit::new(9_000, LimitSource::Memory)));

    let (op_tx, _event_rx, agent_task) = agent.start();
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::SetModel {
            session_id: String::new(),
            model: "openai:memory-switch-after".parse().unwrap(),
            cfg: None,
            reply: reply_tx,
        })
        .await
        .unwrap();
    reply_rx.await.unwrap().expect("the switch succeeds");
    assert_eq!(
        learned(),
        None,
        "forgotten with the model it was learned for"
    );

    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}

/// A rebuild that changes neither the model nor its settings (a mode, an
/// effort, a profile: the config reloaded as is) keeps the learned limit;
/// one that sets the model's window drops it, as the hint says.
#[tokio::test]
async fn a_rebuild_keeps_the_limit_unless_the_model_settings_change() {
    let model: ModelRef = "openai:memory-reload".parse().unwrap();
    let cfg = config::Config {
        model: Some(model.clone()),
        ..config::Config::default()
    };
    let agent = Agent::new(
        build_bundle(build_main_agent_options(
            Some(model.clone()),
            cfg.clone(),
            None,
        ))
        .expect("bundle"),
    );
    providers::resolve_model(&model, &cfg).memory_limit(Some(9_000));
    let (op_tx, _event_rx, agent_task) = agent.start();
    let reload = |cfg: config::Config| {
        let op_tx = op_tx.clone();
        async move {
            let (reply, reply_rx) = tokio::sync::oneshot::channel();
            op_tx
                .send(AgentOp::ReloadConfig {
                    cfg,
                    renames: Vec::new(),
                    session_id: String::new(),
                    reply,
                })
                .await
                .unwrap();
            reply_rx.await.unwrap().expect("the reload succeeds");
        }
    };

    reload(cfg.clone()).await;
    let learned = |cfg: &config::Config| providers::model_limits(&model, cfg).input;
    assert_eq!(
        learned(&cfg),
        Some(Limit::new(9_000, LimitSource::Memory)),
        "kept"
    );

    let mut windowed = cfg.clone();
    windowed.set_model_settings(
        &model,
        model::ModelSettings {
            context_window: Some(16_384),
            ..model::ModelSettings::default()
        },
    );
    reload(windowed.clone()).await;
    assert_eq!(learned(&windowed), None, "the window set drops it");

    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}

/// While the window is unknown the budget cannot hold requests under a
/// learned limit, so the problem does not promise it.
#[tokio::test]
async fn an_unknown_window_makes_no_promise() {
    struct Unbounded(OutOfMemory);
    #[async_trait::async_trait]
    impl model::Model for Unbounded {
        #[expect(
            clippy::unnecessary_literal_bound,
            reason = "the trait method returns &str, and this type's name is a fixed literal"
        )]
        fn name(&self) -> &str {
            "out-of-memory-unbounded"
        }
        fn limits(&self) -> model::ModelLimits {
            model::ModelLimits {
                window: None,
                ..self.0.limits()
            }
        }
        fn memory_limit(&self, tokens: Option<usize>) {
            self.0.memory_limit(tokens);
        }
        async fn complete(
            &self,
            request: model::CompletionRequest,
        ) -> Result<model::CompletionResponse, model::ModelError> {
            self.0.complete(request).await
        }
        fn stream(&self, request: model::CompletionRequest) -> model::BoxStream {
            self.0.stream(request)
        }
    }
    let agent = test_agent_with_model_and_capabilities(
        Arc::new(Unbounded(OutOfMemory::new(true))),
        test_workspace_dirs(),
        Vec::new(),
    );
    let (op_tx, mut event_rx, agent_task) = agent.start();
    op_tx
        .send(AgentOp::Chat {
            session_id: String::new(),
            text: "hello".to_string(),
            images: Vec::new(),
        })
        .await
        .unwrap();
    let message = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(AgentEvent::Error {
                source: AgentErrorSource::OutOfMemory,
                message,
            }) = event_rx.recv().await
            {
                return message;
            }
        }
    })
    .await
    .expect("the turn fails out of memory");
    assert_eq!(message, "Insufficient memory for the KV cache.");

    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}
