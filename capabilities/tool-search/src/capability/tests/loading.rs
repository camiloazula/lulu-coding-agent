//! What a call or a search loads, and what it names instead.

use super::*;

/// A weak model that calls a hidden tool without `search_tools` first still
/// has the call run (dispatch needs only the handler); the call loads the
/// tool, so the next request advertises it and the note stops naming it.
#[tokio::test]
async fn calling_a_hidden_tool_directly_loads_it() {
    let capability = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let defs = [def("read", false), def("web_fetch", true)];

    let (names, note) = request(&capability, &ctx, &defs).await;
    assert_eq!(names, ["read"]);
    assert!(note.contains("web_fetch"), "{note}");

    let mut result = String::from("ok");
    capability
        .after_tool(&ctx, "web_fetch", &serde_json::json!({}), &mut result)
        .await;
    assert_eq!(result, "ok", "the result is left alone");

    let (names, note) = request(&capability, &ctx, &defs).await;
    assert_eq!(names, ["read", "web_fetch"]);
    assert!(!note.contains("web_fetch"), "{note}");
}

/// A call to a tool that is not hidden, or to one nobody knows, loads nothing.
#[tokio::test]
async fn calling_a_core_or_unknown_tool_loads_nothing() {
    let capability = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let defs = [def("read", false), def("web_fetch", true)];
    request(&capability, &ctx, &defs).await;

    for name in ["read", "no_such_tool"] {
        capability
            .after_tool(&ctx, name, &serde_json::json!({}), &mut String::new())
            .await;
    }
    let (names, _) = request(&capability, &ctx, &defs).await;
    assert_eq!(names, ["read"]);
}

/// An unlisted tool (a capability with nothing configured) is not named in the
/// note, and the note is gone when nothing else is hidden; no worded search
/// finds the tool, and its exact name loads it.
#[tokio::test]
async fn an_unlisted_tool_is_not_in_the_note_and_loads_by_its_exact_name() {
    let capability = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let defs = [
        def("read", false),
        def("web_fetch", true),
        def("mcp_list_servers", true).unlisted(),
    ];

    let (names, note) = request(&capability, &ctx, &defs).await;
    assert_eq!(names, ["read"]);
    assert!(note.contains("web_fetch"), "{note}");
    assert!(!note.contains("mcp_list_servers"), "{note}");

    let only_unlisted = [def("read", false), def("mcp_list_servers", true).unlisted()];
    let ctx2 = CapabilityContext::detached();
    let (_, note) = request(&capability, &ctx2, &only_unlisted).await;
    assert!(note.is_empty(), "nothing listed, so no note: {note}");

    // Words of its name do not load it.
    let data = capability
        .search_tools(
            ctx2.clone(),
            SearchToolsArgs {
                query: Some("mcp servers".into()),
            },
        )
        .await
        .unwrap()
        .data
        .unwrap();
    assert!(data.loaded.is_empty());
    let (names, _) = request(&capability, &ctx2, &only_unlisted).await;
    assert_eq!(names, ["read"]);

    // Its exact name does.
    let loaded = capability
        .search_tools(
            ctx2.clone(),
            SearchToolsArgs {
                query: Some("`mcp_list_servers`".into()),
            },
        )
        .await
        .unwrap()
        .data
        .unwrap()
        .loaded;
    assert_eq!(loaded.len(), 1);
    let (names, _) = request(&capability, &ctx2, &only_unlisted).await;
    assert_eq!(names, ["read", "mcp_list_servers"]);
}

#[test]
fn discovery_note_names_a_group_on_one_line() {
    let entry = |name: &str, group: Option<&'static str>| CatalogEntry {
        name: name.into(),
        description: format!("Do {name}. More words."),
        listed: true,
        group,
    };
    let note = discovery_note(&[
        entry("page_open", Some("control a page")),
        entry("web_fetch", None),
        entry("page_click", Some("control a page")),
        entry("ast_search", Some("search code")),
    ])
    .expect("hidden tools produce a note");
    let lines: Vec<&str> = note.lines().filter(|line| line.starts_with("- ")).collect();
    assert_eq!(
        lines,
        [
            "- page_open, page_click: control a page",
            "- web_fetch: Do web_fetch",
            "- ast_search: search code",
        ],
        "{note}"
    );
}

/// A plugin's MCP tools carry its server's name in theirs
/// (`mcp__lulu-chrome__navigate_page`); a query that names the plugin or the
/// server, in any spelling of the separators, finds them, and one that names
/// none of them does not.
#[test]
fn a_plugins_tools_are_found_by_the_plugin_or_server_name() {
    let entry = |name: &str, description: &str| CatalogEntry {
        name: name.into(),
        description: description.into(),
        listed: true,
        group: None,
    };
    let cat = vec![
        entry(
            "mcp__lulu-chrome__navigate_page",
            "MCP `lulu-chrome` tool `navigate_page`: Go to a URL",
        ),
        entry(
            "mcp__lulu-chrome__take_screenshot",
            "MCP `lulu-chrome` tool `take_screenshot`: Take a screenshot",
        ),
        entry("web_fetch", "Fetch a URL and return content"),
        entry("web_search", "Search the web"),
    ];
    let names = |query: &str| loaded(&cat, query);
    let chrome = [
        "mcp__lulu-chrome__navigate_page",
        "mcp__lulu-chrome__take_screenshot",
    ];
    assert_eq!(names("chrome browser plugin"), chrome);
    assert_eq!(names("chrome"), chrome);
    assert_eq!(names("lulu-chrome"), chrome);
    assert_eq!(names("lulu chrome"), chrome);
    assert_eq!(names("navigate page"), [chrome[0]]);
    assert_eq!(names("mcp__lulu-chrome__take_screenshot"), [chrome[1]]);
    // An exact tool name still finds that tool only.
    assert_eq!(names("web_fetch"), ["web_fetch"]);
    assert!(names("firefox plugin").is_empty());
}

/// A query that names a server matches every tool it has; one search loads only
/// the best few, so the requests after it do not each carry thirty schemas.
/// The rest are named, best first.
#[tokio::test]
async fn a_search_loads_the_best_few_and_names_the_rest() {
    let capability = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let browser = |name: &str| {
        ToolDef::new(
            format!("mcp__chrome__{name}"),
            format!("MCP `chrome` tool `{name}`: Acts in the browser"),
            serde_json::json!({}),
        )
        .deferred()
    };
    let mut defs = vec![def("read", false)];
    let names = [
        "click",
        "drag",
        "fill",
        "hover",
        "list_pages",
        "new_page",
        "press_key",
        "resize_page",
        "select_page",
        "take_snapshot",
        "upload_file",
        "navigate_page",
    ];
    defs.extend(names.iter().map(|name| browser(name)));
    let _ = request(&capability, &ctx, &defs).await;

    // The server's name is in every name: with a word that names one tool, that
    // tool loads and not eight arbitrary ones.
    let response = capability
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("chrome navigate".into()),
            },
        )
        .await
        .unwrap();
    let data = response.data.unwrap();
    assert_eq!(data.loaded.len(), 1);
    assert_eq!(data.loaded[0].name, "mcp__chrome__navigate_page");
    assert!(data.not_loaded.is_empty());
    let (advertised, _) = request(&capability, &ctx, &defs).await;
    assert_eq!(advertised.len(), 2, "{advertised:?}");

    // The server's name alone loads the best eight, and the rest are named.
    let ctx = CapabilityContext::detached();
    let _ = request(&capability, &ctx, &defs).await;
    let response = capability
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("chrome".into()),
            },
        )
        .await
        .unwrap();
    assert!(
        response.summary.contains("4 more matched"),
        "{}",
        response.summary
    );
    let data = response.data.unwrap();
    assert_eq!(data.loaded.len(), MAX_LOADED_PER_SEARCH);
    assert_eq!(data.not_loaded.len(), names.len() - MAX_LOADED_PER_SEARCH);
    let (advertised, _) = request(&capability, &ctx, &defs).await;
    assert_eq!(
        advertised.len(),
        1 + MAX_LOADED_PER_SEARCH,
        "{advertised:?}"
    );
    for name in &data.not_loaded {
        assert!(!advertised.contains(name), "{name} was not loaded");
    }
}

/// The cheapest call must not be the one that loads the most: a `query` that is
/// missing, empty, blank or made of words under three characters loads nothing
/// and names the tools that can be loaded; so does one that matches nothing.
#[tokio::test]
async fn a_query_with_nothing_to_match_loads_nothing_and_names_the_tools() {
    let capability = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let defs = [
        def("read", false),
        def("web_fetch", true),
        def("describe_image", true),
        def("mcp_list_servers", true).unlisted(),
    ];
    let _ = request(&capability, &ctx, &defs).await;

    for query in [None, Some(""), Some("   "), Some("an a")] {
        let response = capability
            .search_tools(
                ctx.clone(),
                SearchToolsArgs {
                    query: query.map(str::to_string),
                },
            )
            .await
            .unwrap();
        assert_eq!(response.code, capabilities_core::ToolCode::Ok);
        let says = if query == Some("an a") {
            "Nothing loaded: a word needs 3 or more letters. Call one of the tools in \
             `not_loaded` by its name, or search with longer words."
        } else {
            "Nothing loaded. Call one of the tools in `not_loaded` by its name, or search with \
             words for what you need."
        };
        assert_eq!(response.summary, says, "{query:?}");
        let data = response.data.unwrap();
        assert!(data.loaded.is_empty(), "{query:?}");
        assert_eq!(
            data.not_loaded,
            ["web_fetch", "describe_image"],
            "an unlisted tool is not offered: {query:?}"
        );
        let (advertised, _) = request(&capability, &ctx, &defs).await;
        assert_eq!(advertised, ["read"], "{query:?} loaded nothing");
    }

    // A query that matches nothing is no dead end either.
    let response = capability
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("compile kubernetes manifests".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(response.code, capabilities_core::ToolCode::Ok);
    assert_eq!(
        response.summary,
        "No tool matched \"compile kubernetes manifests\", and nothing loaded. Call one of the \
         tools in `not_loaded` by its name, or search with other words."
    );
    let data = response.data.unwrap();
    assert!(data.loaded.is_empty());
    assert_eq!(data.not_loaded, ["web_fetch", "describe_image"]);
    let (advertised, _) = request(&capability, &ctx, &defs).await;
    assert_eq!(advertised, ["read"]);

    // The query a summary quotes is cut, whole characters only, so what to do
    // next survives the `MAX_SUMMARY_BYTES` a summary keeps.
    let long = "é".repeat(60);
    let response = capability
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some(long.clone()),
            },
        )
        .await
        .unwrap();
    assert!(response.summary.contains("…\""), "{}", response.summary);
    assert!(
        response.summary.ends_with("or search with other words."),
        "{}",
        response.summary
    );

    // A matching query still loads.
    let response = capability
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("fetch a url".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(response.data.unwrap().loaded[0].name, "web_fetch");
    let (advertised, _) = request(&capability, &ctx, &defs).await;
    assert_eq!(advertised, ["read", "web_fetch"]);
}

/// With every tool already loaded, a query of any kind says there is nothing to
/// load. With only unlisted tools hidden, the answer is another one: nothing
/// can be listed, and a tool can still be called by its name.
#[tokio::test]
async fn an_empty_catalog_has_nothing_to_load() {
    let capability = ToolSearchCapability;
    let nothing = "No additional tools to load — everything is already available.";

    // No request has run: the catalog is empty.
    let ctx = CapabilityContext::detached();
    for query in [None, Some("fetch".to_string())] {
        let response = capability
            .search_tools(ctx.clone(), SearchToolsArgs { query })
            .await
            .unwrap();
        assert_eq!(response.summary, nothing);
        let data = response.data.unwrap();
        assert!(data.loaded.is_empty() && data.not_loaded.is_empty());
    }

    // Only an unlisted tool is hidden: no worded query loads it, and it is
    // never offered by name.
    let ctx = CapabilityContext::detached();
    let defs = [def("read", false), def("mcp_list_servers", true).unlisted()];
    let _ = request(&capability, &ctx, &defs).await;
    let response = capability
        .search_tools(ctx.clone(), SearchToolsArgs { query: None })
        .await
        .unwrap();
    assert_eq!(
        response.summary,
        "Nothing loaded, and no tool can be listed. A tool can still be called by its name."
    );
    assert_ne!(response.summary, nothing, "a tool is left to call");
    let data = response.data.unwrap();
    assert!(data.loaded.is_empty() && data.not_loaded.is_empty());

    // A query that matches nothing says the same, with its words.
    let response = capability
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("compile kubernetes".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        response.summary,
        "No tool matched \"compile kubernetes\", and nothing loaded. No tool can be listed; a \
         tool can still be called by its name."
    );
    assert!(response.data.unwrap().not_loaded.is_empty());
    let (advertised, _) = request(&capability, &ctx, &defs).await;
    assert_eq!(advertised, ["read"], "nothing loaded");

    // Words of its name do not load it; its exact name does.
    let response = capability
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("mcp servers".into()),
            },
        )
        .await
        .unwrap();
    assert!(response.data.unwrap().loaded.is_empty());
    let response = capability
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("mcp_list_servers".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(response.data.unwrap().loaded[0].name, "mcp_list_servers");
    let (advertised, _) = request(&capability, &ctx, &defs).await;
    assert_eq!(advertised, ["read", "mcp_list_servers"]);
}

/// The schema says `query` is optional and carries no `default`, which `OpenAI`'s
/// strict mode would turn into a required field.
#[test]
fn the_query_is_optional_and_has_no_schema_default() {
    let schema = capabilities_core::model_schema::<SearchToolsArgs>();
    let query = &schema["properties"]["query"];
    assert_eq!(query["type"], "string", "{schema}");
    assert!(query.get("default").is_none(), "{schema}");
    assert!(schema.get("required").is_none(), "{schema}");
    for args in [serde_json::json!({}), serde_json::json!({"query": null})] {
        let args: SearchToolsArgs = serde_json::from_value(args).unwrap();
        assert!(args.query.is_none());
    }
    assert_eq!(
        query["description"],
        "Words for what you need to do, such as \"fetch a web page\"."
    );
}

/// The words the model reads, pinned.
#[test]
fn search_tools_says_what_an_empty_query_does() {
    let tools = ToolSearchCapability.tools();
    let def = &tools[0].def;
    assert_eq!(
        def.description,
        "Load more tools by what you need to do. The tools whose name or description has a word \
         of `query` become callable; with no `query` it lists their names and loads none."
    );
}

#[test]
fn discovery_note_lists_hidden_or_none() {
    assert!(discovery_note(&[]).is_none());
    let note = discovery_note(&[CatalogEntry {
        name: "web_fetch".into(),
        description: "Fetch a URL and return its content.".into(),
        listed: true,
        group: None,
    }])
    .expect("hidden tools produce a note");
    assert!(note.contains("search_tools"));
    assert!(note.contains("web_fetch"));
}
