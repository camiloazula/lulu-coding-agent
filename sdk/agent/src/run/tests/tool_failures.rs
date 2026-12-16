//! The five ways a tool call fails before or after its handler, side by
//! side, each with the whole result the model reads: the handler's own
//! `Err`, arguments that do not decode, a result that does not encode, a
//! handler that panics, and a name no tool has. Whatever type carries the
//! failure, these words are what the model gets.
use super::*;

/// The arguments of [`typed_tool`]: a path it needs.
#[derive(serde::Deserialize)]
struct NeedsPath {
    #[expect(dead_code, reason = "decoded, never read: the call only has to fit")]
    path: String,
}

/// A map with a key no JSON object can have: it does not encode.
type Unencodable = std::collections::BTreeMap<(u8, u8), u8>;

fn def(name: &str) -> ToolDef {
    ToolDef::new(
        name,
        "fails",
        serde_json::json!({
            "type": "object",
            "properties": {"path": {"type": "string"}},
            "required": ["path"]
        }),
    )
}

/// A typed tool that needs a `path` and answers with a map that cannot
/// encode.
fn typed_tool(name: &str) -> Tool<CapabilityContext> {
    Tool::typed(
        def(name),
        |_ctx: CapabilityContext, _args: NeedsPath| async move {
            Ok::<Unencodable, String>(Unencodable::from([((1, 2), 3)]))
        },
    )
    .read_only()
}

fn failing_tool() -> Tool<CapabilityContext> {
    Tool::from_def(
        def("fails"),
        |_ctx: CapabilityContext, _args: serde_json::Value| async move {
            Err::<String, String>("the disk is full".to_string())
        },
    )
    .read_only()
}

fn explode() -> Result<String, String> {
    panic!("tool-failure-marker-41c2")
}

fn panicking_tool() -> Tool<CapabilityContext> {
    Tool::from_def(
        def("explodes"),
        |_ctx: CapabilityContext, _args: serde_json::Value| async move { explode() },
    )
    .read_only()
}

/// The one result the model reads for a call of `name` with `args`.
async fn result_of(name: &str, args: &str) -> String {
    let model = ScriptedModel::new(vec![call_turn("c1", name, args), text_turn("done")]);
    let agent = Runner::<CapabilityContext, String>::builder()
        .model_arc(Arc::new(model))
        .system_prompt("sys")
        .tool(failing_tool())
        .tool(typed_tool("encodes_badly"))
        .tool(panicking_tool())
        .capabilities(vec![Arc::new(
            capability_permission::PermissionCapability::default(),
        )])
        .build()
        .expect("test agent has a model");
    let ctx = CapabilityContext::detached();
    set_session_mode(&ctx, capability_permission::Mode::Bypass);
    let result = agent
        .run_request(ctx, RunRequest::prompt("go"))
        .await
        .expect("the turn completes");
    let results: Vec<String> = result
        .new_messages
        .iter()
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::ToolResult { content, .. } => Some(content.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(results.len(), 1, "{results:?}");
    results.into_iter().next().unwrap_or_default()
}

#[tokio::test]
async fn each_failure_of_a_call_reads_as_it_did() {
    let cases = [
        (
            "fails",
            r#"{"path":"a"}"#,
            r#"{"code":"error","error":"the disk is full"}"#,
        ),
        (
            "encodes_badly",
            "{}",
            r#"{"code":"error","error":"tool argument decode failed: missing field `path`"}"#,
        ),
        (
            "encodes_badly",
            r#"{"path":"a"}"#,
            r#"{"code":"error","error":"tool result encode failed: key must be a string"}"#,
        ),
        (
            "explodes",
            r#"{"path":"a"}"#,
            r#"{"code":"error","error":"tool 'explodes' panicked: tool-failure-marker-41c2"}"#,
        ),
        (
            "no_such_tool",
            r#"{"path":"a"}"#,
            "{\"code\":\"error\",\"error\":\"unknown tool: no_such_tool. Call a tool by its exact \
             name, or answer if you already have enough. The tools you can call now: fails, \
             encodes_badly, explodes.\"}",
        ),
    ];
    for (name, args, expected) in cases {
        assert_eq!(result_of(name, args).await, expected, "{name} {args}");
    }
}
