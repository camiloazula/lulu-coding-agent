use super::*;
use capabilities_core::RequestHooks;

struct SecretInjectingCap;

#[async_trait::async_trait]
impl Capability for SecretInjectingCap {
    fn name(&self) -> &'static str {
        "secret-injecting-cap"
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            request: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl RequestHooks for SecretInjectingCap {
    async fn before_request(&self, _ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        edit.messages.push(Message::user(format!(
            "session guide says api_key={}",
            fake_anthropic_key()
        )));
        edit.system_suffix.push_str("runtime suffix says ");
        edit.system_suffix.push_str(&fake_password_assignment());
    }
}

struct DropToolResultCap;

#[async_trait::async_trait]
impl Capability for DropToolResultCap {
    fn name(&self) -> &'static str {
        "drop-tool-result-cap"
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            request: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl RequestHooks for DropToolResultCap {
    async fn before_request(&self, _ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        for message in edit.messages.iter_mut() {
            message.parts.retain(
                |part| !matches!(part, Part::ToolResult { call_id, .. } if call_id == "c1"),
            );
        }
    }
}

fn request_contains_tool_call(messages: &[Message], id: &str) -> bool {
    messages.iter().any(|message| {
        message
            .parts
            .iter()
            .any(|part| matches!(part, Part::ToolCall { id: call_id, .. } if call_id == id))
    })
}

fn request_contains_tool_result(messages: &[Message], id: &str) -> bool {
    messages.iter().any(|message| {
        message
            .parts
            .iter()
            .any(|part| matches!(part, Part::ToolResult { call_id, .. } if call_id == id))
    })
}

#[tokio::test]
async fn before_request_orphaned_tool_result_edit_is_repaired_before_model() {
    let seen = Arc::new(HookMutex::new(None));
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording_tool(seen))
            .capabilities(vec![Arc::new(DropToolResultCap)])
            .build()
            .expect("test agent has a model"),
    );

    let out = agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run should succeed after repairing request copy");
    assert_eq!(*out.output().expect("the run finished"), "done");

    let reqs = requests.lock().expect("requests lock");
    assert_eq!(reqs.len(), 2);
    let repaired = &reqs[1].messages;
    assert!(
        !request_contains_tool_call(repaired, "c1"),
        "orphaned ToolCall must be dropped from the outgoing request"
    );
    assert!(
        !request_contains_tool_result(repaired, "c1"),
        "the test capability deliberately removed the matching ToolResult"
    );
}

#[tokio::test]
async fn request_boundary_redacts_hook_messages_and_system_suffix() {
    let model = ScriptedModel::new(vec![vec![
        StreamEvent::TextDelta("ok".into()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::EndTurn),
        },
    ]]);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("base system")
            .capabilities(vec![Arc::new(SecretInjectingCap)])
            .build()
            .expect("test agent has a model"),
    );

    let result = agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run should complete");
    assert_eq!(*result.output().expect("the run finished"), "ok");

    let reqs = requests.lock().expect("requests");
    assert_eq!(reqs.len(), 1);
    let wire_text = reqs[0]
        .messages
        .iter()
        .map(Message::text_content)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !wire_text.contains(&fake_anthropic_key()),
        "workspace-context-style injected message secret leaked to request"
    );
    assert!(
        !wire_text.contains("fixture-secret-value"),
        "system_suffix secret leaked to request"
    );
    assert!(
        wire_text.contains("[redacted:api_key]") && wire_text.contains("[redacted:generic_secret]"),
        "request should carry redaction markers instead of raw secrets: {wire_text}"
    );
}
