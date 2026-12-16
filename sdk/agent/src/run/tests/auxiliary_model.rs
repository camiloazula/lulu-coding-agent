use super::*;
use capabilities_core::CapabilityContext;
use model::{CompletionRequest, CompletionResponse, ToolChoice};

/// Records every `complete` request; the run loop itself is never driven here.
struct CapturingModel {
    seen: Arc<Mutex<Vec<CompletionRequest>>>,
    provider: model::ProviderName,
}

#[async_trait::async_trait]
impl Model for CapturingModel {
    fn name(&self) -> &'static str {
        "capturing"
    }
    fn protocol(&self) -> Option<model::BackendProtocol> {
        Some(model::BackendProtocol::Anthropic)
    }
    fn provider(&self) -> Option<&model::ProviderName> {
        Some(&self.provider)
    }
    async fn complete(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse, model::ModelError> {
        self.seen.lock().unwrap().push(request);
        Ok(CompletionResponse {
            message: Message::assistant_text(""),
            usage: Usage::default(),
            stop_reason: StopReason::EndTurn,
        })
    }
    fn stream(&self, _request: CompletionRequest) -> model::BoxStream {
        unreachable!("this test only completes")
    }
}

/// The model a capability is handed through `ModelScope::handle` is
/// the redaction pass around the live client. This pins the seam itself, not
/// the decorator: a request built by a capability and sent through the handle
/// — the `auto` classifier's, `describe_image`'s — reaches the client scrubbed,
/// and the handle still reports the client's own provider.
#[tokio::test]
async fn the_capability_model_handle_scrubs_what_it_forwards() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let agent: Runner<CapabilityContext, String> = Runner::builder()
        .model(CapturingModel {
            seen: seen.clone(),
            provider: model::ProviderName::new("Work Claude").unwrap(),
        })
        .system_prompt("sys")
        .capabilities(Vec::new())
        .build()
        .expect("test agent has a model");

    let ctx = api::context::hook_ctx(
        &agent.core,
        &CapabilityContext::detached(),
        1,
        &Usage::default(),
        "run",
    )
    .expect("a production adapter yields a context");
    let handle = ctx.model.handle.expect("the run's model is on the context");
    assert_eq!(
        handle.protocol(),
        Some(model::BackendProtocol::Anthropic),
        "the wrapped handle reports the client's protocol"
    );

    let key = fake_anthropic_key();
    handle
        .complete(CompletionRequest {
            messages: vec![Message::user(format!(
                "Arguments: {{\"content\":\"{key}\"}}"
            ))],
            tools: Vec::new(),
            reasoning: None,
            max_tokens: None,
            tool_choice: ToolChoice::Auto,
        })
        .await
        .unwrap();

    let seen = seen.lock().unwrap();
    let text = seen[0].messages[0].text_content();
    assert!(
        !text.contains(&key),
        "the secret reached the client: {text}"
    );
    assert!(text.contains("[redacted:api_key]"), "{text}");
}

/// The context a tool HANDLER receives carries the live run state — the model
/// handle above all, plus run id, step and model name — not just the caller's
/// bare context with a call id stamped on. This drives a real tool call
/// through the run loop, because the unit tests that set `ctx.model.handle` by hand
/// let `describe_image` ship with `model: None` in production.
#[tokio::test]
async fn a_tool_handler_receives_the_run_enriched_context() {
    #[derive(Debug, Clone, PartialEq)]
    struct Seen {
        has_model: bool,
        model_name: String,
        provider: Option<model::ProviderName>,
        run_id_set: bool,
        step: u32,
        tool_call_id: String,
    }
    let seen: Arc<Mutex<Option<Seen>>> = Arc::new(Mutex::new(None));
    let seen_for_tool = seen.clone();
    let tool = Tool::from_def(
        ToolDef::new(
            "peek",
            "records its context",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |ctx: CapabilityContext, _args: serde_json::Value| {
            let seen = seen_for_tool.clone();
            async move {
                *seen.lock().expect("seen lock") = Some(Seen {
                    has_model: ctx.model.handle.is_some(),
                    model_name: ctx.model.name.to_string(),
                    provider: ctx.model.provider,
                    run_id_set: !ctx.run.id.is_empty(),
                    step: ctx.run.iteration,
                    tool_call_id: ctx.call.id.to_string(),
                });
                Ok::<String, String>("{}".to_string())
            }
        },
    )
    .read_only();

    let model = ScriptedModel::new(vec![call_turn("c1", "peek", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(tool)
            .capabilities(Vec::new())
            .build()
            .expect("test agent has a model"),
    );

    agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run succeeds");

    let seen = seen
        .lock()
        .expect("seen lock")
        .clone()
        .expect("the tool ran");
    assert_eq!(
        seen,
        Seen {
            has_model: true,
            model_name: "scripted-mock".to_string(),
            provider: None,
            run_id_set: true,
            step: 1,
            tool_call_id: "c1".to_string(),
        }
    );
}
