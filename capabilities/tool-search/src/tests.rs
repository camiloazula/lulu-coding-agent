use super::*;

fn def(name: &str, deferred: bool) -> ToolDef {
    let d = ToolDef::new(name, format!("desc for {name}"), serde_json::json!({}));
    if deferred {
        d.deferred()
    } else {
        d
    }
}

#[test]
fn tool_metadata_is_complete() {
    capabilities_core::check_tool_metadata(&ToolSearchCapability.tools()).unwrap();
    capabilities_core::check_tool_display(&ToolSearchCapability.tools()).unwrap();
}

#[test]
fn retain_keeps_core_and_active_drops_hidden() {
    let mut defs = vec![
        def("read", false),
        def("web_fetch", true),
        def("web_search", true),
    ];
    let mut active = HashSet::new();
    active.insert("web_search".to_string());
    retain_advertised(&mut defs, &active);
    let names: Vec<&str> = defs.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(
        names,
        ["read", "web_search"],
        "core + activated kept; hidden dropped"
    );
}

#[test]
fn search_matches_by_word_and_empty_loads_all() {
    let cat = vec![
        CatalogEntry {
            name: "web_fetch".into(),
            description: "Fetch a URL and return content".into(),
            listed: true,
            group: None,
        },
        CatalogEntry {
            name: "describe_image".into(),
            description: "Analyze an image".into(),
            listed: true,
            group: None,
        },
    ];
    let hits = search_catalog(&cat, "fetch a web page");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].name, "web_fetch");
    // Empty query loads everything.
    assert_eq!(search_catalog(&cat, "  ").len(), 2);
    // Only-short-words query matches nothing (no significant tokens).
    assert!(search_catalog(&cat, "an a").is_empty());
}

#[test]
fn short_desc_takes_first_sentence_and_caps() {
    assert_eq!(short_desc("Fetch a URL. Then more."), "Fetch a URL");
    let long = "x".repeat(150);
    assert!(short_desc(&long).chars().count() <= 101); // 100 + ellipsis

    // A cut falls between words, never inside one.
    let words = "Fetch a URL and return its content as markdown (HTML), a fenced code block (JSON), or text (plain/markdown)";
    let cut = short_desc(words);
    assert!(cut.ends_with('…'), "{cut}");
    assert!(
        words.starts_with(cut.trim_end_matches('…')),
        "a prefix of the text: {cut}"
    );
    let kept = cut.trim_end_matches('…');
    assert!(
        words[kept.len()..].starts_with(' '),
        "ends at a word boundary: {cut}"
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

#[tokio::test]
async fn before_request_filters_and_search_tools_activates() {
    let cap = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let mut messages = Vec::new();
    let mut suffix = String::new();
    let mut tools = vec![def("read", false), def("web_fetch", true)];

    // First request: web_fetch is hidden, discovery note mentions it.
    {
        let mut edit = RequestEdit {
            messages: &mut messages,
            system_suffix: &mut suffix,
            tool_defs: &mut tools,
        };
        cap.before_request(&ctx, &mut edit).await;
    }
    assert_eq!(
        tools.iter().map(|t| t.name.clone()).collect::<Vec<_>>(),
        ["read"]
    );
    assert!(suffix.contains("web_fetch"), "hidden tool surfaced by name");

    // Model loads it.
    let resp = cap
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: "fetch a url".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(resp.data.unwrap().loaded.len(), 1);

    // Next request: now activated, so web_fetch is advertised.
    let mut tools2 = vec![def("read", false), def("web_fetch", true)];
    let mut suffix2 = String::new();
    {
        let mut edit = RequestEdit {
            messages: &mut messages,
            system_suffix: &mut suffix2,
            tool_defs: &mut tools2,
        };
        cap.before_request(&ctx, &mut edit).await;
    }
    assert!(
        tools2.iter().any(|t| t.name == "web_fetch"),
        "activated tool is advertised on the next request"
    );

    ctx.session_state.clear();
    let mut tools3 = vec![def("read", false), def("web_fetch", true)];
    let mut suffix3 = String::new();
    {
        let mut edit = RequestEdit {
            messages: &mut messages,
            system_suffix: &mut suffix3,
            tool_defs: &mut tools3,
        };
        cap.before_request(&ctx, &mut edit).await;
    }
    assert_eq!(
        tools3.iter().map(|t| t.name.clone()).collect::<Vec<_>>(),
        ["read"],
        "session reset clears activated deferred tools"
    );
    assert!(suffix3.contains("web_fetch"));
}

#[tokio::test]
async fn dry_run_preview_does_not_replace_live_catalog() {
    let cap = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let mut messages = Vec::new();

    let mut live_suffix = String::new();
    let mut live_tools = vec![def("read", false), def("web_fetch", true)];
    {
        let mut edit = RequestEdit {
            messages: &mut messages,
            system_suffix: &mut live_suffix,
            tool_defs: &mut live_tools,
        };
        cap.before_request(&ctx, &mut edit).await;
    }

    let mut preview_ctx = ctx.clone();
    preview_ctx.dry_run = true;
    let mut preview_suffix = String::new();
    let mut preview_tools = vec![def("read", false), def("image_describe", true)];
    {
        let mut edit = RequestEdit {
            messages: &mut messages,
            system_suffix: &mut preview_suffix,
            tool_defs: &mut preview_tools,
        };
        cap.before_request(&preview_ctx, &mut edit).await;
    }
    assert!(preview_suffix.contains("image_describe"));
    assert_eq!(
        preview_tools
            .iter()
            .map(|t| t.name.clone())
            .collect::<Vec<_>>(),
        ["read"],
        "dry-run still filters the disposable preview tool list"
    );

    let no_preview_tool = cap
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: "image".into(),
            },
        )
        .await
        .unwrap();
    assert!(
        no_preview_tool.data.unwrap().loaded.is_empty(),
        "dry-run catalog must not become visible to the live search_tools handler"
    );

    let live_tool = cap
        .search_tools(
            ctx,
            SearchToolsArgs {
                query: "fetch".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(live_tool.data.unwrap().loaded[0].name, "web_fetch");
}

#[tokio::test]
async fn activated_deferred_tools_are_session_scoped() {
    let cap = ToolSearchCapability;
    let ctx_one = CapabilityContext::detached();
    let ctx_two = CapabilityContext::detached();
    let mut messages = Vec::new();

    for ctx in [&ctx_one, &ctx_two] {
        let mut suffix = String::new();
        let mut tools = vec![def("read", false), def("web_fetch", true)];
        let mut edit = RequestEdit {
            messages: &mut messages,
            system_suffix: &mut suffix,
            tool_defs: &mut tools,
        };
        cap.before_request(ctx, &mut edit).await;
    }

    cap.search_tools(
        ctx_one.clone(),
        SearchToolsArgs {
            query: "fetch".into(),
        },
    )
    .await
    .unwrap();

    let mut suffix_one = String::new();
    let mut tools_one = vec![def("read", false), def("web_fetch", true)];
    let mut edit_one = RequestEdit {
        messages: &mut messages,
        system_suffix: &mut suffix_one,
        tool_defs: &mut tools_one,
    };
    cap.before_request(&ctx_one, &mut edit_one).await;

    let mut suffix_two = String::new();
    let mut tools_two = vec![def("read", false), def("web_fetch", true)];
    let mut edit_two = RequestEdit {
        messages: &mut messages,
        system_suffix: &mut suffix_two,
        tool_defs: &mut tools_two,
    };
    cap.before_request(&ctx_two, &mut edit_two).await;

    assert!(tools_one.iter().any(|t| t.name == "web_fetch"));
    assert_eq!(
        tools_two.iter().map(|t| t.name.clone()).collect::<Vec<_>>(),
        ["read"],
        "activation in one session must not leak to another"
    );
}

/// Run one `before_request` over `defs` and return the advertised names and
/// the note.
async fn request(
    cap: &ToolSearchCapability,
    ctx: &CapabilityContext,
    defs: &[ToolDef],
) -> (Vec<String>, String) {
    let mut tools = defs.to_vec();
    let mut messages = Vec::new();
    let mut suffix = String::new();
    let mut edit = RequestEdit {
        messages: &mut messages,
        system_suffix: &mut suffix,
        tool_defs: &mut tools,
    };
    cap.before_request(ctx, &mut edit).await;
    (tools.into_iter().map(|t| t.name).collect(), suffix)
}

/// A weak model that calls a hidden tool without `search_tools` first still
/// has the call run (dispatch needs only the handler); the call loads the
/// tool, so the next request advertises it and the note stops naming it.
#[tokio::test]
async fn calling_a_hidden_tool_directly_loads_it() {
    let cap = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let defs = [def("read", false), def("web_fetch", true)];

    let (names, note) = request(&cap, &ctx, &defs).await;
    assert_eq!(names, ["read"]);
    assert!(note.contains("web_fetch"), "{note}");

    let mut result = String::from("ok");
    cap.after_tool(&ctx, "web_fetch", &serde_json::json!({}), &mut result)
        .await;
    assert_eq!(result, "ok", "the result is left alone");

    let (names, note) = request(&cap, &ctx, &defs).await;
    assert_eq!(names, ["read", "web_fetch"]);
    assert!(!note.contains("web_fetch"), "{note}");
}

/// A call to a tool that is not hidden, or to one nobody knows, loads nothing.
#[tokio::test]
async fn calling_a_core_or_unknown_tool_loads_nothing() {
    let cap = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let defs = [def("read", false), def("web_fetch", true)];
    request(&cap, &ctx, &defs).await;

    for name in ["read", "no_such_tool"] {
        cap.after_tool(&ctx, name, &serde_json::json!({}), &mut String::new())
            .await;
    }
    let (names, _) = request(&cap, &ctx, &defs).await;
    assert_eq!(names, ["read"]);
}

/// An unlisted tool (a capability with nothing configured) is not named in the
/// note, and the note is gone when nothing else is hidden; the tool is still
/// found by `search_tools` and loaded.
#[tokio::test]
async fn an_unlisted_tool_is_not_in_the_note_but_stays_loadable() {
    let cap = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let defs = [
        def("read", false),
        def("web_fetch", true),
        def("mcp_list_servers", true).unlisted(),
    ];

    let (names, note) = request(&cap, &ctx, &defs).await;
    assert_eq!(names, ["read"]);
    assert!(note.contains("web_fetch"), "{note}");
    assert!(!note.contains("mcp_list_servers"), "{note}");

    let only_unlisted = [def("read", false), def("mcp_list_servers", true).unlisted()];
    let ctx2 = CapabilityContext::detached();
    let (_, note) = request(&cap, &ctx2, &only_unlisted).await;
    assert!(note.is_empty(), "nothing listed, so no note: {note}");

    let loaded = cap
        .search_tools(
            ctx2.clone(),
            SearchToolsArgs {
                query: "mcp servers".into(),
            },
        )
        .await
        .unwrap()
        .data
        .unwrap()
        .loaded;
    assert_eq!(loaded.len(), 1);
    let (names, _) = request(&cap, &ctx2, &only_unlisted).await;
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
    let lines: Vec<&str> = note.lines().filter(|l| l.starts_with("- ")).collect();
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

/// A plugin's MCP tools carry its server id in their names
/// (`mcp__lulu-chrome_chrome__navigate_page`); a query that names the plugin or
/// the server, in any spelling of the separators, finds them, and one that
/// names none of them does not.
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
            "mcp__lulu-chrome_chrome__navigate_page",
            "MCP `lulu-chrome/chrome` tool `navigate_page`: Go to a URL",
        ),
        entry(
            "mcp__lulu-chrome_chrome__take_screenshot",
            "MCP `lulu-chrome/chrome` tool `take_screenshot`: Take a screenshot",
        ),
        entry("web_fetch", "Fetch a URL and return content"),
        entry("web_search", "Search the web"),
    ];
    let names = |query: &str| -> Vec<String> {
        search_catalog(&cat, query)
            .into_iter()
            .map(|e| e.name)
            .collect()
    };
    let chrome = [
        "mcp__lulu-chrome_chrome__navigate_page",
        "mcp__lulu-chrome_chrome__take_screenshot",
    ];
    assert_eq!(names("chrome browser plugin"), chrome);
    assert_eq!(names("chrome"), chrome);
    assert_eq!(names("lulu-chrome/chrome"), chrome);
    assert_eq!(names("lulu chrome chrome"), chrome);
    assert_eq!(names("navigate page"), [chrome[0]]);
    assert_eq!(
        names("mcp__lulu-chrome_chrome__take_screenshot"),
        [chrome[1]]
    );
    // An exact tool name still finds that tool only.
    assert_eq!(names("web_fetch"), ["web_fetch"]);
    assert!(names("firefox plugin").is_empty());
}

/// A query that names a server matches every tool it has; one search loads only
/// the best few, so the requests after it do not each carry thirty schemas.
/// The rest are named, best first, and an empty query still loads them all.
#[tokio::test]
async fn a_search_loads_the_best_few_and_names_the_rest() {
    let cap = ToolSearchCapability;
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
    let _ = request(&cap, &ctx, &defs).await;

    let resp = cap
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: "chrome navigate".into(),
            },
        )
        .await
        .unwrap();
    assert!(resp.summary.contains("4 more matched"), "{}", resp.summary);
    let data = resp.data.unwrap();
    assert_eq!(data.loaded.len(), MAX_LOADED_PER_SEARCH);
    assert_eq!(
        data.loaded[0].name, "mcp__chrome__navigate_page",
        "the tool both words name comes first"
    );
    assert_eq!(data.not_loaded.len(), names.len() - MAX_LOADED_PER_SEARCH);
    let (advertised, _) = request(&cap, &ctx, &defs).await;
    assert_eq!(
        advertised.len(),
        1 + MAX_LOADED_PER_SEARCH,
        "{advertised:?}"
    );
    for name in &data.not_loaded {
        assert!(!advertised.contains(name), "{name} was not loaded");
    }

    // An empty query is a request for all of them.
    let resp = cap
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: String::new(),
            },
        )
        .await
        .unwrap();
    assert!(resp.data.unwrap().not_loaded.is_empty());
    let (advertised, _) = request(&cap, &ctx, &defs).await;
    assert_eq!(advertised.len(), defs.len());
}

/// A word found in a tool's name counts for more than one found only in its
/// description; equal matches keep the catalog's order.
#[test]
fn a_match_in_the_name_ranks_above_one_in_the_description() {
    let entry = |name: &str, description: &str| CatalogEntry {
        name: name.into(),
        description: description.into(),
        listed: true,
        group: None,
    };
    let cat = vec![
        entry("history_lookup", "Find an earlier turn and its screenshot"),
        entry("take_screenshot", "Take a picture of the page"),
        entry("web_fetch", "Fetch a page"),
    ];
    let names: Vec<String> = search_catalog(&cat, "screenshot page")
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["take_screenshot", "history_lookup", "web_fetch"]);
}
