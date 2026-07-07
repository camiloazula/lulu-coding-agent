#![allow(dead_code)]

use std::sync::{Arc, PoisonError};

use agent::{build_agent, AgentBundle};
use capabilities_core::Compactor;
use model::Message;
use tokio::sync::mpsc;

use super::*;
use crate::engine::support::{
    build_main_agent_options, new_session_id, BusyDisposition, CompactOutcome, TurnFlow,
};
use crate::turn::TurnOutcome;

// A real bundle built offline: `build_agent` only constructs a provider
// client (no network) and discovers the built-in capabilities, so this is
// a fast, deterministic way to get an `Engine` for the busy-op tests.
fn test_engine() -> Engine {
    let bundle = build_agent(build_main_agent_options(
        "openai:test-model".into(),
        config::Config::default(),
        None,
    ));
    Engine::new(bundle)
}

/// An engine whose model reports the given context window — set via the
/// per-model `context_window` config (there's no runtime override anymore).
fn test_engine_with_window(window: usize) -> Engine {
    test_engine_with_window_and_registry(window, None)
}

fn test_engine_with_window_and_registry(
    window: usize,
    registry: Option<Arc<capabilities_core::Registry>>,
) -> Engine {
    let mut cfg = config::Config::default();
    cfg.set_model_settings(
        "openai:test-model",
        model::ModelSettings {
            context_window: Some(window),
            ..model::ModelSettings::default()
        },
    );
    let mut opts = build_main_agent_options("openai:test-model".into(), cfg, None);
    opts.registry = registry;
    let bundle = build_agent(opts);
    Engine::new(bundle)
}

struct TextModel {
    text: String,
    context_window: usize,
}

#[async_trait::async_trait]
impl model::Model for TextModel {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "text-test-model"
    }

    fn context_window_tokens(&self) -> usize {
        self.context_window
    }

    async fn complete(
        &self,
        _req: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Ok(model::CompletionResponse {
            message: Message::assistant_text(self.text.clone()),
            usage: model::Usage::default(),
            stop_reason: model::StopReason::EndTurn,
        })
    }

    fn stream(&self, _req: model::CompletionRequest) -> model::BoxStream {
        let events = vec![
            Ok(model::StreamEvent::TextDelta(self.text.clone())),
            Ok(model::StreamEvent::Done {
                usage: model::Usage::default(),
                stop: Some(model::StopReason::EndTurn),
            }),
        ];
        Box::pin(futures::stream::iter(events))
    }
}

struct ResetCountingCap {
    resets: Arc<std::sync::atomic::AtomicUsize>,
}

impl capabilities_core::Capability for ResetCountingCap {
    fn name(&self) -> &'static str {
        "reset-counting"
    }
    fn reset_session(&self) {
        self.resets
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

fn test_engine_with_text_model(text: impl Into<String>, context_window: usize) -> Engine {
    let model = Arc::new(TextModel {
        text: text.into(),
        context_window,
    });
    let agent = Arc::new(
        agent::Agent::<agent::CapabilityContext, String>::builder()
            .model_arc(model)
            .system_prompt("sys")
            .build(),
    );
    Engine::new(AgentBundle {
        agent,
        config: Arc::new(config::Config::default()),
        model_name: "text-test-model".into(),
        registry: None,
    })
}

struct WorkspaceGuard {
    _lock: tokio::sync::OwnedMutexGuard<()>,
    old: Vec<std::path::PathBuf>,
    root: std::path::PathBuf,
}

impl WorkspaceGuard {
    async fn new(label: &str) -> Self {
        static WORKSPACE_LOCK: std::sync::OnceLock<Arc<tokio::sync::Mutex<()>>> =
            std::sync::OnceLock::new();
        let lock = WORKSPACE_LOCK
            .get_or_init(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
            .lock_owned()
            .await;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root = std::env::temp_dir().join(format!(
            "lulu-engine-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).expect("create temp workspace");
        let old = capabilities_core::workspace_dirs();
        capabilities_core::set_workspace_dirs(vec![root.clone()]);
        Self {
            _lock: lock,
            old,
            root,
        }
    }

    fn path(&self) -> &std::path::Path {
        &self.root
    }
}

impl Drop for WorkspaceGuard {
    fn drop(&mut self) {
        capabilities_core::set_workspace_dirs(self.old.clone());
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

mod busy;
mod compaction;
mod session;
