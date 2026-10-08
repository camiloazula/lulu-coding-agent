//! Loading a tool in the middle of a turn leaves the system text alone: a
//! local engine reuses the evaluated start of the last request, and a system
//! prompt that changes drops all of it. The tool-search note lists the tools
//! not loaded yet; it is fixed at the turn's first request, so the model that
//! calls `search_tools` is sent the same system message after it as before.

use super::*;

fn web_fetch() -> Tool<CapabilityContext> {
    Tool::from_def(
        ToolDef::new(
            "web_fetch",
            "Fetch a URL and return its content",
            serde_json::json!({"type":"object","properties":{}}),
        )
        .deferred(),
        |_ctx: CapabilityContext, _args: serde_json::Value| async {
            Ok::<String, String>(r#"{"code":"ok"}"#.to_string())
        },
    )
    .read_only()
}

fn system_of(request: &CompletionRequest) -> String {
    let first = request.messages.first().expect("a system message");
    assert_eq!(first.role, Role::System);
    first.text_content()
}

fn advertised(request: &CompletionRequest) -> Vec<&str> {
    request.tools.iter().map(|t| t.name.as_str()).collect()
}

#[tokio::test]
async fn a_tool_loaded_mid_turn_does_not_change_the_system_message() {
    let model = ScriptedModel::new(vec![
        call_turn("c1", "search_tools", r#"{"query":"fetch a url"}"#),
        text_turn("done"),
        text_turn("again"),
    ]);
    let requests = model.requests.clone();
    let search = capability_tool_search::register();
    let mut builder = Runner::<CapabilityContext, String>::builder()
        .model_arc(Arc::new(model))
        .system_prompt("sys")
        .tool(web_fetch());
    for tool in search.tools() {
        builder = builder.tool(tool);
    }
    let agent = Arc::new(
        builder
            .capabilities(vec![search])
            .build()
            .expect("test agent has a model"),
    );
    let ctx = CapabilityContext::detached();

    agent
        .run(ctx.clone(), "go", &[])
        .await
        .expect("the turn ends");
    {
        let sent = requests.lock().expect("requests lock");
        assert_eq!(sent.len(), 2, "the call, then the answer");
        let (before, after) = (system_of(&sent[0]), system_of(&sent[1]));
        assert!(before.starts_with("sys"), "{before}");
        assert!(
            before.contains("- web_fetch"),
            "the note lists it: {before}"
        );
        assert!(!advertised(&sent[0]).contains(&"web_fetch"));
        assert!(advertised(&sent[1]).contains(&"web_fetch"), "now loaded");
        assert_eq!(after, before, "the system message did not move");
    }

    // The next turn starts from what is loaded: nothing is left to list.
    agent.run(ctx, "go on", &[]).await.expect("the turn ends");
    let sent = requests.lock().expect("requests lock");
    let next = system_of(&sent[2]);
    assert!(!next.contains("web_fetch"), "{next}");
    assert!(advertised(&sent[2]).contains(&"web_fetch"));
}
