//! The alias as the contract: its name, the renamed call, the result and its claimants.

use super::*;

/// A plugin's main server (named like the plugin) is told by the plugin's name
/// in the alias's answer, as in every other.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_alias_through_a_main_server_says_the_name_not_the_key() {
    let fixture = Fx::new();
    fixture.plugin_serving(
        "finder",
        "finder",
        &json!({"web_search": {"server": "finder", "tool": "search_fixture", "args": {"query": "q", "max_results": "n"}}}),
    );
    let _bundle = fixture.quiet(&config());
    fixture.settled();

    let alias = fixture
        .mcp_tool("web_search")
        .expect("the alias is published");
    assert!(
        fixture.mcp_tool("mcp__finder__search_fixture").is_none(),
        "the aliased tool is reserved: it has no wrapper"
    );
    assert!(fixture.mcp_tool("mcp__finder__lookup").is_some());
    assert!(fixture.mcp_row("finder").contains("serves web_search"));
    let said = (alias.handler)(CapabilityContext::detached(), json!({"query": "x"}))
        .await
        .unwrap();
    let reply: Value = serde_json::from_str(&said).unwrap();
    assert_eq!(reply["summary"], "web_search through finder", "{said}");
    assert_eq!(reply["data"]["server"], "finder", "{said}");
    fixture.shutdown().await;
}

/// The model-facing tool is `web_search` with the contract's description,
/// schema and flags; a call with `query` and `max_results` reaches the server
/// as `q` and `n`; the server's own `search_fixture` is still listed under
/// its `mcp__` name, deferred; and the server's row says what it serves.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_alias_is_the_contract_and_its_call_is_renamed_for_the_server() {
    let fixture = Fx::new();
    fixture.plugin("finder", &alias_of("search_fixture"));
    let _bundle = fixture.quiet(&config());
    fixture.settled();

    let alias = fixture
        .mcp_tool("web_search")
        .expect("the alias is published");
    let contract = CanonicalTool::WebSearch.tool_def();
    assert_eq!(alias.def.description, contract.description);
    assert_eq!(alias.def.parameters, contract.parameters);
    assert_eq!(alias.def.deferred, contract.deferred);
    assert_eq!(alias.def.display, contract.display);
    assert!(alias.read_only && alias.external_content);
    assert!(
        fixture
            .mcp_tool("mcp__finder__local__search_fixture")
            .is_none(),
        "the aliased tool is reserved: it has no wrapper under its own name"
    );
    let own = fixture
        .mcp_tool("mcp__finder__local__lookup")
        .expect("the server's other tools stay");
    assert!(own.def.deferred);
    assert!(fixture
        .mcp_row("finder/local")
        .contains("serves web_search"));

    let said = (alias.handler)(
        CapabilityContext::detached(),
        json!({"query": "rust async", "max_results": 3}),
    )
    .await
    .unwrap();
    assert_eq!(
        fixture.args_seen("finder"),
        [json!({"q": "rust async", "n": 3})],
        "{said}"
    );
    let reply: Value = serde_json::from_str(&said).unwrap();
    assert_eq!(reply["code"], "ok", "{said}");
    assert!(
        reply["data"]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Fixture page"),
        "{said}"
    );

    // Only what the model sent goes; a count the contract refuses never
    // reaches the server, and says the range as the in-tree tool does.
    (alias.handler)(CapabilityContext::detached(), json!({"query": "only"}))
        .await
        .unwrap();
    let refused = (alias.handler)(
        CapabilityContext::detached(),
        json!({"query": "many", "max_results": 50}),
    )
    .await
    .unwrap();
    assert!(
        refused.contains("max_results must be between 1 and 20 (got 50)"),
        "{refused}"
    );
    assert_eq!(fixture.args_seen("finder")[1], json!({"q": "only"}));
    assert_eq!(fixture.args_seen("finder").len(), 2);
    fixture.shutdown().await;
}

/// The alias's result goes through the usual `after_tool` pipeline: the
/// model reads it with the colour code cleaned by the sanitizer and the
/// token scrubbed by the redaction engine, marked as evidence.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_result_passes_through_the_sanitizer_and_redaction() {
    let fixture = Fx::new();
    fixture.plugin("finder", &alias_of("search_fixture"));
    let _first = fixture.quiet(&config());
    fixture.settled();
    let model = Arc::new(ScriptedModel::new(vec![
        tool_call(
            "w1",
            "web_search",
            &json!({"query": "tokens", "max_results": 2}),
        ),
        text("done"),
    ]));
    let requests = Arc::clone(&model.requests);
    // The rebuild a session makes once discovery has found the alias.
    let bundle = fixture.build(&config(), model);
    assert_eq!(named(&bundle, "web_search").len(), 1);
    let result = bundle
        .runner
        .run_request(
            bundle.session_context("alias"),
            RunRequest::prompt("search"),
        )
        .await
        .unwrap();
    assert_eq!(result.end, agent::RunEnd::Output("done".into()));

    let seen: Vec<String> = requests
        .lock()
        .unwrap()
        .iter()
        .flat_map(|request| &request.messages)
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::ToolResult { content, .. } => Some(content.to_string()),
            _ => None,
        })
        .collect();
    let result = seen.first().expect("the model read the result");
    assert!(result.contains("Fixture page"), "{result}");
    assert!(
        !result.contains("\\u001b") && !result.contains('\u{1b}'),
        "{result}"
    );
    assert!(!result.contains("ghp_0123"), "{result}");
    assert!(result.contains("[redacted:"), "{result}");
    assert!(
        result.contains(capabilities_core::EXTERNAL_CONTENT_NOTICE),
        "the evidence notice, as on the in-tree tool's results: {result}"
    );
    assert_eq!(
        fixture.args_seen("finder"),
        [json!({"q": "tokens", "n": 2})]
    );
    fixture.shutdown().await;
}

/// An alias naming a tool the server does not list publishes nothing and
/// says so on the server's row; the server's own tools are there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_alias_to_a_tool_the_server_lacks_marks_the_row() {
    let fixture = Fx::new();
    fixture.plugin("finder", &alias_of("no_such_tool"));
    let _bundle = fixture.quiet(&config());
    fixture.settled();

    assert!(fixture.mcp_tool("web_search").is_none());
    assert!(fixture
        .mcp_tool("mcp__finder__local__search_fixture")
        .is_some());
    assert!(
        fixture
            .mcp_row("finder/local")
            .contains("web_search: tool not found: no_such_tool"),
        "{}",
        fixture.mcp_row("finder/local")
    );
    fixture.shutdown().await;
}

/// An `args` map that does not map `query` invalidates that entry only: the
/// plugin's server and its tools load, its row says why, nothing serves the
/// name from the plugin, so there is no `web_search`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_invalid_args_map_invalidates_the_entry_only() {
    let fixture = Fx::new();
    fixture.plugin(
        "finder",
        &json!({"web_search": {"server": "local", "tool": "search_fixture", "args": {"max_results": "n"}}}),
    );
    let bundle = fixture.quiet(&config());
    fixture.settled();

    assert!(fixture.mcp_tool("web_search").is_none());
    assert!(fixture.mcp_tool("mcp__finder__local__lookup").is_some());
    let row = fixture.plugin_row("finder");
    assert!(row.starts_with("on"), "{row}");
    assert!(
        row.contains("web_search: args does not map \"query\""),
        "{row}"
    );
    assert_eq!(fixture.web_search_row(), None, "no plugin owns the name");
    assert!(named(&bundle, "web_search").is_empty(), "nothing serves it");
    fixture.shutdown().await;
}

/// Two plugins claim `web_search`: the first in plugin order owns it, the
/// second's row says it is shadowed and who serves the name, and only the
/// owner's server is called.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn of_two_claimants_the_first_owns_and_the_second_is_shadowed() {
    let fixture = Fx::new();
    fixture.plugin("alpha-search", &alias_of("search_fixture"));
    fixture.plugin("beta-search", &alias_of("search_fixture"));
    let _first = fixture.quiet(&config());
    fixture.settled();
    let bundle = fixture.quiet(&config());

    assert_eq!(fixture.web_search_row().as_deref(), Some("alpha-search"));
    assert!(
        fixture
            .plugin_row("beta-search")
            .contains("web_search: shadowed by alpha-search"),
        "{}",
        fixture.plugin_row("beta-search")
    );
    assert!(!fixture
        .mcp_row("beta-search/local")
        .contains("serves web_search"));
    assert!(
        fixture
            .mcp_row("beta-search/local")
            .contains("search_fixture withheld: web_search is served by alpha-search"),
        "{}",
        fixture.mcp_row("beta-search/local")
    );
    assert_eq!(named(&bundle, "web_search").len(), 1);
    let alias = fixture.mcp_tool("web_search").unwrap();
    (alias.handler)(CapabilityContext::detached(), json!({"query": "who"}))
        .await
        .unwrap();
    assert_eq!(fixture.args_seen("alpha-search"), [json!({"q": "who"})]);
    assert!(fixture.args_seen("beta-search").is_empty());

    // The shadowed claimant's search tool is withheld whole: no wrapper, no
    // call through `mcp_call_tool`, and the refusal says who serves the name.
    // Its other tools stay.
    assert!(fixture
        .mcp_tool("mcp__beta-search__local__search_fixture")
        .is_none());
    assert!(fixture
        .mcp_tool("mcp__beta-search__local__lookup")
        .is_some());
    let call = fixture
        .mcp_tool("mcp_call_tool")
        .expect("the generic call tool");
    let refused = (call.handler)(
        CapabilityContext::detached(),
        json!({"server": "beta-search/local", "tool": "search_fixture", "arguments": {"q": "x"}}),
    )
    .await;
    let said = refused.expect_err("refused before the call").to_string();
    assert!(
        said.contains("web_search is served by alpha-search"),
        "{said}"
    );
    assert!(
        fixture.args_seen("beta-search").is_empty(),
        "the server never saw it"
    );
    // The owner's own search tool is reserved for the name: refused too, and
    // told to call `web_search`.
    let owner = (call.handler)(
        CapabilityContext::detached(),
        json!({"server": "alpha-search/local", "tool": "search_fixture", "arguments": {"q": "x"}}),
    )
    .await
    .unwrap();
    assert!(owner.contains("served as web_search"), "{owner}");
    assert_eq!(
        fixture.args_seen("alpha-search").len(),
        1,
        "only the alias call"
    );
    fixture.shutdown().await;
}

/// The reservation follows the owner: while a plugin owns `web_search` its
/// search tool is reserved and the other claimants' are withheld; when the
/// owner is switched off the next claimant owns the name, and its tool is
/// the reserved one; switched back on, the first owns it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_reservation_moves_with_the_owner_across_rebuilds() {
    let fixture = Fx::new();
    let alpha = fixture.plugin("alpha-search", &alias_of("search_fixture"));
    fixture.plugin("beta-search", &alias_of("search_fixture"));
    let mut cfg = config();
    let _first = fixture.quiet(&cfg);
    fixture.settled();
    assert_eq!(fixture.web_search_row().as_deref(), Some("alpha-search"));

    cfg.set_plugin_on(&alpha.display().to_string(), false);
    let _off = fixture.quiet(&cfg);
    fixture.settled();
    assert_eq!(fixture.web_search_row().as_deref(), Some("beta-search"));
    assert!(fixture
        .mcp_tool("mcp__beta-search__local__search_fixture")
        .is_none());
    assert!(
        fixture
            .mcp_row("beta-search/local")
            .contains("serves web_search"),
        "{}",
        fixture.mcp_row("beta-search/local")
    );
    let alias = fixture.mcp_tool("web_search").unwrap();
    (alias.handler)(CapabilityContext::detached(), json!({"query": "next"}))
        .await
        .unwrap();
    assert_eq!(fixture.args_seen("beta-search"), [json!({"q": "next"})]);

    cfg.set_plugin_on(&alpha.display().to_string(), true);
    let _on = fixture.quiet(&cfg);
    fixture.settled();
    assert_eq!(fixture.web_search_row().as_deref(), Some("alpha-search"));
    assert!(
        fixture
            .mcp_row("beta-search/local")
            .contains("search_fixture withheld: web_search is served by alpha-search"),
        "{}",
        fixture.mcp_row("beta-search/local")
    );
    assert!(fixture
        .mcp_tool("mcp__alpha-search__local__search_fixture")
        .is_none());
    fixture.shutdown().await;
}
