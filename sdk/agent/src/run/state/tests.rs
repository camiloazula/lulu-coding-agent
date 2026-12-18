//! Tests of what the run tells the model of the tools it can call.
use super::*;

/// A tool every request may carry.
fn tool(name: &str) -> ToolDef {
    ToolDef::new(name, "d", serde_json::json!({"type": "object"}))
}

/// A deferred tool, which `search_tools` offers unless it is `unlisted`.
fn deferred(name: &str, unlisted: bool) -> ToolDef {
    let mut def = tool(name);
    def.deferred = true;
    def.unlisted = unlisted;
    def
}

/// The list is the request's tools, in its order; deferred tools a request
/// leaves out are mentioned only when `search_tools` can load them.
#[test]
fn an_unknown_tool_lists_what_the_request_advertised() {
    let all = [
        tool("read"),
        tool("bash"),
        tool("search_tools"),
        deferred("page_open", false),
        deferred("hidden", true),
    ];
    let no_read = [all[1].clone(), all[2].clone()];
    let loadable = Advertised::of_request(&no_read, &all);
    assert_eq!(
        loadable.unknown_tool("frob"),
        "unknown tool: frob. Call a tool by its exact name, or answer if you already have \
         enough. More can be loaded with `search_tools`. The tools you can call now: bash, \
         search_tools."
    );

    // The deferred tool is loaded: nothing is left to load but the
    // unlisted one, which `search_tools` does not offer.
    let loaded = [all[1].clone(), all[2].clone(), all[3].clone()];
    assert_eq!(
        Advertised::of_request(&loaded, &all).unknown_tool("frob"),
        "unknown tool: frob. Call a tool by its exact name, or answer if you already have \
         enough. The tools you can call now: bash, search_tools, page_open."
    );

    // Without `search_tools` among the advertised there is no way to load.
    let without = [all[0].clone(), all[1].clone()];
    let text = Advertised::of_request(&without, &all).unknown_tool("frob");
    assert!(!text.contains("search_tools"), "{text}");

    // Before the first request: the tools not deferred.
    assert_eq!(
        Advertised::before_the_first_request(&all).list(),
        "read, bash, search_tools"
    );
}

/// What the model must act on comes first and the list, which can be
/// long, comes last, so a frontend or a later cut that keeps the start of
/// the refusal keeps the instruction: with 60 names of 20 characters the
/// instruction sentence is still before the list.
#[test]
fn the_instruction_comes_before_a_long_list() {
    let tools: Vec<ToolDef> = (0..60)
        .map(|i| tool(&format!("tool_{i:010}_name")))
        .collect();
    assert!(tools.iter().all(|tool| tool.name.len() == 20));
    let said = Advertised::of_request(&tools, &tools).unknown_tool("frob");
    assert!(said.len() > capabilities_core::MAX_ERROR_BYTES, "{said}");
    let envelope = capabilities_core::error_envelope(&said);
    let value: serde_json::Value = serde_json::from_str(&envelope).expect("JSON");
    let error = value["error"].as_str().expect("an error");
    assert_eq!(error, said, "the refusal is whole");
    let instruction = error
        .find("Call a tool by its exact name")
        .expect("the instruction");
    let list = error
        .find("The tools you can call now: ")
        .expect("the list");
    assert!(instruction < list, "{error}");
}
