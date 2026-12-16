#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use std::sync::{Arc, Mutex};

use capabilities_core::{Capability, SessionMemory};
use model::{ModelRef, ProviderName};

use super::markers::incomplete_turn_marker;
use super::*;
use crate::Runner;

mod markup;
mod recording;
mod stored_answer;

/// Answers every request with one fixed text. With `count_factor`, it also
/// counts a request as an engine would: that factor times lulu's estimate,
/// each count noted in `counts`.
struct TextModel {
    text: String,
    context_window: usize,
    count_factor: Option<f64>,
    counts: Arc<std::sync::atomic::AtomicU32>,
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

    fn engine_profile(&self) -> model::EngineProfile {
        text_model_profile()
    }

    fn limits(&self) -> model::ModelLimits {
        model::ModelLimits::with_window(self.context_window, model::LimitSource::Engine)
    }

    async fn count_tokens(&self, request: &model::CompletionRequest) -> Option<usize> {
        let factor = self.count_factor?;
        self.counts
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let estimate = build_breakdown_from_request(
            &request.messages,
            &request.tools,
            0,
            capabilities_core::budget::WindowPlan::new(0),
            "",
        )
        .used_tokens;
        Some((estimate as f64 * factor).ceil() as usize)
    }

    async fn complete(
        &self,
        _req: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Ok(model::CompletionResponse {
            message: Message::assistant_text(self.text.clone()),
            usage: Usage::default(),
            stop_reason: model::StopReason::EndTurn,
        })
    }

    fn stream(&self, _req: model::CompletionRequest) -> model::BoxStream {
        let events = vec![
            Ok(model::StreamEvent::TextDelta(self.text.clone())),
            Ok(model::StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(model::StopReason::EndTurn),
            }),
        ];
        Box::pin(futures::stream::iter(events))
    }
}

/// A bundle over a temporary workspace whose memory capability keeps its
/// transcripts inside that workspace, never the user's home.
struct Fixture {
    bundle: AgentBundle,
    store: Arc<dyn SessionMemory>,
    workspace: tempfile::TempDir,
}

fn fixture(text: &str, context_window: usize, extra: Vec<Arc<dyn Capability>>) -> Fixture {
    fixture_with(
        TextModel {
            text: text.to_string(),
            context_window,
            count_factor: None,
            counts: Arc::default(),
        },
        extra,
    )
}

fn fixture_with(model: TextModel, extra: Vec<Arc<dyn Capability>>) -> Fixture {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let memory = Arc::new(capability_memory::MemoryCapability::with_file_backend(
        workspace.path().join("session-records"),
    ));
    let store = memory.session_memory();
    let mut capabilities: Vec<Arc<dyn Capability>> = vec![memory];
    capabilities.extend(extra);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(capabilities)
            .build()
            .expect("test agent has a model"),
    );
    let bundle = AgentBundle::new(
        agent,
        Arc::new(config::Config::default()),
        Some(ModelRef::new(ProviderName::openai(), "text-test-model")),
        None,
        vec![workspace.path().to_path_buf()],
    )
    .expect("test bundle has unambiguous singleton resources");
    Fixture {
        bundle,
        store,
        workspace,
    }
}

fn request(session_id: &str, text: &str) -> TurnRequest {
    TurnRequest {
        session_id: session_id.to_string(),
        run_id: crate::bundle::tool_offload::new_run_id(),
        text: text.to_string(),
        images: Vec::new(),
        approval: Arc::new(capabilities_core::DeniedApproval),
        cleanup_tracker: AsyncCleanupTracker::default(),
        retry: false,
    }
}

async fn settle(bundle: &AgentBundle, session_id: &str, text: &str) -> SettledTurn {
    match bundle.run_turn(request(session_id, text), None).await {
        Ok(TurnEnd::Settled(settled)) => settled,
        Ok(TurnEnd::Deferred(_)) => panic!("a text answer does not defer"),
        Err(error) => panic!("the turn runs: {error}"),
    }
}

/// A profile no engine has, so a test can tell it was carried.
fn text_model_profile() -> model::EngineProfile {
    model::EngineProfile {
        enforcement: model::Fact::Documented(model::Enforcement::NoLimit),
        ..model::EngineProfile::UNKNOWN
    }
}
