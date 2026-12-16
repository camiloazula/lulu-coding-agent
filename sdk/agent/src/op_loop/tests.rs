#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::sync::{Arc, Mutex};

use crate::{build_bundle, AgentBundle};
use model::{Message, ModelRef, ProviderName};
use tokio::sync::mpsc;

use super::build_main_agent_options;
use super::interruption::{CompactionEnd, Interrupted};
use super::*;
use std::ops::ControlFlow;

// A real bundle built offline: `build_bundle` only constructs a provider
// client (no network) and discovers the built-in capabilities, so this is
// a fast, deterministic way to get an `Agent` for the busy-op tests.
fn test_agent() -> Agent {
    let bundle = build_bundle(build_main_agent_options(
        Some("openai:test-model".parse().unwrap()),
        config::Config::default(),
        None,
    ))
    .expect("valid test bundle");
    Agent::new(bundle)
}

fn test_agent_with_window_and_registry(
    window: usize,
    registry: Option<Arc<capabilities_core::Registry>>,
) -> Agent {
    let mut cfg = config::Config::default();
    cfg.set_model_settings(
        &"openai:test-model".parse().unwrap(),
        model::ModelSettings {
            context_window: Some(window),
            ..model::ModelSettings::default()
        },
    );
    let mut options =
        build_main_agent_options(Some("openai:test-model".parse().unwrap()), cfg, None);
    options.registry = registry;
    let bundle = build_bundle(options).expect("valid test bundle");
    Agent::new(bundle)
}

struct TextModel {
    text: String,
    context_window: usize,
}

struct PendingModel;

#[async_trait::async_trait]
impl model::Model for PendingModel {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "pending-test-model"
    }

    async fn complete(
        &self,
        _req: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        std::future::pending().await
    }

    fn stream(&self, _req: model::CompletionRequest) -> model::BoxStream {
        Box::pin(futures::stream::pending())
    }
}

#[async_trait::async_trait]
impl model::Model for TextModel {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "text-test-model"
    }

    fn limits(&self) -> model::ModelLimits {
        model::ModelLimits::with_window(self.context_window, model::LimitSource::Engine)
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
    fn hooks(&self) -> capabilities_core::Hooks<'_> {
        capabilities_core::Hooks {
            lifecycle: Some(self),
            ..capabilities_core::Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl capabilities_core::Lifecycle for ResetCountingCap {
    async fn reset_session(&self, _source: SessionSource) {
        tokio::task::yield_now().await;
        self.resets
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

struct ShutdownCountingCap {
    shutdowns: Arc<std::sync::atomic::AtomicUsize>,
}

impl capabilities_core::Capability for ShutdownCountingCap {
    fn name(&self) -> &'static str {
        "shutdown-counting"
    }

    fn hooks(&self) -> capabilities_core::Hooks<'_> {
        capabilities_core::Hooks {
            lifecycle: Some(self),
            ..capabilities_core::Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl capabilities_core::Lifecycle for ShutdownCountingCap {
    async fn shutdown(&self, _reason: capabilities_core::SessionEndReason) {
        tokio::task::yield_now().await;
        self.shutdowns
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

fn test_agent_with_capability(capability: Arc<dyn capabilities_core::Capability>) -> Agent {
    test_agent_with_capabilities(vec![capability])
}

fn test_agent_with_capabilities(
    capabilities: Vec<Arc<dyn capabilities_core::Capability>>,
) -> Agent {
    let model = Arc::new(TextModel {
        text: "ok".to_string(),
        context_window: 8_192,
    });
    let runner = Arc::new(
        crate::Runner::<crate::CapabilityContext, String>::builder()
            .model_arc(model)
            .system_prompt("sys")
            .capabilities(capabilities)
            .build()
            .expect("test agent has a model"),
    );
    Agent::new(
        AgentBundle::new(
            runner,
            Arc::new(config::Config::default()),
            Some(ModelRef::new(ProviderName::openai(), "text-test-model")),
            None,
            test_workspace_dirs(),
        )
        .expect("test bundle has unambiguous singleton resources"),
    )
}

fn test_agent_with_text_model(text: impl Into<String>, context_window: usize) -> Agent {
    test_agent_with_text_model_in(text, context_window, test_workspace_dirs())
}

/// A workspace root for agents whose tests save nothing: one fixed directory
/// under the system temp dir, so no test depends on (or writes under) the
/// working directory. Tests that persist use a [`WorkspaceGuard`] instead.
fn test_workspace_dirs() -> Vec<std::path::PathBuf> {
    let root = std::env::temp_dir().join("lulu-agent-session-tests");
    std::fs::create_dir_all(&root).expect("create shared test workspace");
    vec![root]
}

fn test_agent_with_text_model_in(
    text: impl Into<String>,
    context_window: usize,
    workspace_dirs: Vec<std::path::PathBuf>,
) -> Agent {
    test_agent_with_text_model_and_capabilities(text, context_window, workspace_dirs, Vec::new())
}

/// A text-model agent whose bundle loads `capabilities`, e.g. a memory
/// capability on a temporary transcript directory.
fn test_agent_with_text_model_and_capabilities(
    text: impl Into<String>,
    context_window: usize,
    workspace_dirs: Vec<std::path::PathBuf>,
    capabilities: Vec<Arc<dyn capabilities_core::Capability>>,
) -> Agent {
    let model = Arc::new(TextModel {
        text: text.into(),
        context_window,
    });
    test_agent_with_model_and_capabilities(model, workspace_dirs, capabilities)
}

fn test_agent_with_model_and_capabilities(
    model: Arc<dyn model::Model>,
    workspace_dirs: Vec<std::path::PathBuf>,
    capabilities: Vec<Arc<dyn capabilities_core::Capability>>,
) -> Agent {
    let runner = Arc::new(
        crate::Runner::<crate::CapabilityContext, String>::builder()
            .model_arc(model)
            .system_prompt("sys")
            .capabilities(capabilities)
            .build()
            .expect("test agent has a model"),
    );
    Agent::new(
        AgentBundle::new(
            runner,
            Arc::new(config::Config::default()),
            Some(ModelRef::new(ProviderName::openai(), "text-test-model")),
            None,
            workspace_dirs,
        )
        .expect("test bundle has unambiguous singleton resources"),
    )
}

struct WorkspaceGuard {
    root: std::path::PathBuf,
}

impl WorkspaceGuard {
    fn new(label: &str) -> Self {
        // The clock alone is not unique: parallel tests with one label can
        // read the same coarse timestamp and share (then delete) a directory.
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root = std::env::temp_dir().join(format!(
            "lulu-agent-{label}-{}-{nanos}-{serial}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).expect("create temp workspace");
        Self { root }
    }

    fn path(&self) -> &std::path::Path {
        &self.root
    }

    /// The memory capability on this workspace's private transcript
    /// directory, never the user's home.
    fn memory(&self) -> Arc<capability_memory::MemoryCapability> {
        Arc::new(capability_memory::MemoryCapability::with_file_backend(
            self.root.join("session-records"),
        ))
    }

    /// A text-model agent on this workspace whose bundle loads its memory.
    fn agent_with_memory(
        &self,
        text: impl Into<String>,
        context_window: usize,
    ) -> (Agent, Arc<dyn capabilities_core::SessionMemory>) {
        let memory = self.memory();
        let handle = memory.session_memory();
        let agent = test_agent_with_text_model_and_capabilities(
            text,
            context_window,
            vec![self.root.clone()],
            vec![memory],
        );
        (agent, handle)
    }
}

impl Drop for WorkspaceGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

mod busy;
mod capability_panics;
mod compaction;
mod denials;
mod first_reading;
mod lifecycle;
mod limits_reread;
mod live_settings;
mod memory_limit;
mod new_defaults;
mod rebuild;
mod record;
mod registries;
mod rename_effort;
mod session_source;
mod shell;
mod status;
mod stopped_jobs;
mod turns;
mod working_set;
