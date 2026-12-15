//! Loading a tool in the middle of a turn leaves the start of the system text
//! alone: a local engine reuses the evaluated start of the last request, and a
//! system prompt that changes drops all of it. The tool-search note lists the
//! tools not loaded yet; when `search_tools` loads one, the note's own bytes
//! move, and so does whatever a capability registered after tool-search adds
//! behind it (in `lulu`, the skills index), but nothing before it. This
//! passes on `main` too: it pins the order, it is not a test of a change.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::dispatch_order::OrderCap;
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
async fn a_tool_loaded_mid_turn_leaves_the_system_message_before_the_note_unchanged() {
    let model = ScriptedModel::new(vec![
        call_turn("c1", "search_tools", r#"{"query":"fetch a url"}"#),
        text_turn("done"),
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
    let log = Arc::default();
    let agent = Arc::new(
        builder
            .capabilities(vec![
                OrderCap::arc("stable", &log),
                search,
                OrderCap::arc("after", &log),
            ])
            .build()
            .expect("test agent has a model"),
    );

    agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("the turn ends");
    let sent = requests.lock().expect("requests lock");
    assert_eq!(sent.len(), 2, "the call, then the answer");
    let (before, after) = (system_of(&sent[0]), system_of(&sent[1]));

    let note = before
        .find("More tools, not loaded yet")
        .expect("the note comes after the rest");
    let head = before[..note].trim_end();
    assert!(
        head.starts_with("sys") && head.contains("[stable]"),
        "{before}"
    );
    assert!(before[note..].contains("- web_fetch"), "{before}");
    assert!(!advertised(&sent[0]).contains(&"web_fetch"));

    // The tool is loaded: its line leaves the note (the whole note, as it was
    // the only tool), what is registered after it follows, and not one byte
    // before it changes.
    assert!(advertised(&sent[1]).contains(&"web_fetch"), "now loaded");
    assert!(after.starts_with(head), "the system start moved: {after}");
    assert!(!after.contains("More tools, not loaded yet"), "{after}");
    assert!(
        before.ends_with("[after]") && after.ends_with("[after]"),
        "{after}"
    );
}

/// A model that calls a hidden tool without `search_tools` first still gets
/// its result (the handler is registered), and the call loads the tool: the
/// next request advertises it.
#[tokio::test]
async fn a_hidden_tool_called_directly_runs_and_is_advertised_afterwards() {
    let model = ScriptedModel::new(vec![call_turn("c1", "web_fetch", "{}"), text_turn("done")]);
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

    agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("the turn ends");
    let sent = requests.lock().expect("requests lock");
    assert_eq!(sent.len(), 2, "the call, then the answer");
    assert!(!advertised(&sent[0]).contains(&"web_fetch"), "hidden first");
    assert!(
        advertised(&sent[1]).contains(&"web_fetch"),
        "loaded by the call"
    );
    assert!(!system_of(&sent[1]).contains("- web_fetch"));
    let results: Vec<String> = sent[1]
        .messages
        .iter()
        .flat_map(|m| &m.parts)
        .filter_map(|part| match part {
            Part::ToolResult { content, .. } => Some(content.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(results[0].contains(r#""code":"ok""#), "{results:?}");
}
