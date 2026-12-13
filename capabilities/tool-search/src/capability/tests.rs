#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use std::collections::HashSet;

use model::ToolDef;

use crate::tools::tool_search::{
    query_words, short_desc, tokens, word_matches, MAX_LOADED_PER_SEARCH, MAX_NAMED,
    MAX_QUERY_WORDS,
};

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
fn search_matches_by_word_and_a_query_with_no_word_matches_nothing() {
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
    assert_eq!(loaded(&cat, "fetch a web page"), ["web_fetch"]);
    // An empty query matches nothing.
    assert!(loaded(&cat, "").is_empty());
    assert!(loaded(&cat, "  ").is_empty());
    // Only-short-words query matches nothing (no significant tokens).
    assert!(loaded(&cat, "an a").is_empty());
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
                query: Some("fetch a url".into()),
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

    ctx.session.state.clear();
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
    preview_ctx.run.dry_run = true;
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
                query: Some("image".into()),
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
                query: Some("fetch".into()),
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
            query: Some("fetch".into()),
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
/// note, and the note is gone when nothing else is hidden; no worded search
/// finds the tool, and its exact name loads it.
#[tokio::test]
async fn an_unlisted_tool_is_not_in_the_note_and_loads_by_its_exact_name() {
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

    // Words of its name do not load it.
    let data = cap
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
    let (names, _) = request(&cap, &ctx2, &only_unlisted).await;
    assert_eq!(names, ["read"]);

    // Its exact name does.
    let loaded = cap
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

    // The server's name is in every name: with a word that names one tool, that
    // tool loads and not eight arbitrary ones.
    let resp = cap
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("chrome navigate".into()),
            },
        )
        .await
        .unwrap();
    let data = resp.data.unwrap();
    assert_eq!(data.loaded.len(), 1);
    assert_eq!(data.loaded[0].name, "mcp__chrome__navigate_page");
    assert!(data.not_loaded.is_empty());
    let (advertised, _) = request(&cap, &ctx, &defs).await;
    assert_eq!(advertised.len(), 2, "{advertised:?}");

    // The server's name alone loads the best eight, and the rest are named.
    let ctx = CapabilityContext::detached();
    let _ = request(&cap, &ctx, &defs).await;
    let resp = cap
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("chrome".into()),
            },
        )
        .await
        .unwrap();
    assert!(resp.summary.contains("4 more matched"), "{}", resp.summary);
    let data = resp.data.unwrap();
    assert_eq!(data.loaded.len(), MAX_LOADED_PER_SEARCH);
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
}

/// The cheapest call must not be the one that loads the most: a `query` that is
/// missing, empty, blank or made of words under three characters loads nothing
/// and names the tools that can be loaded; so does one that matches nothing.
#[tokio::test]
async fn a_query_with_nothing_to_match_loads_nothing_and_names_the_tools() {
    let cap = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let defs = [
        def("read", false),
        def("web_fetch", true),
        def("describe_image", true),
        def("mcp_list_servers", true).unlisted(),
    ];
    let _ = request(&cap, &ctx, &defs).await;

    for query in [None, Some(""), Some("   "), Some("an a")] {
        let resp = cap
            .search_tools(
                ctx.clone(),
                SearchToolsArgs {
                    query: query.map(str::to_string),
                },
            )
            .await
            .unwrap();
        assert_eq!(resp.code, capabilities_core::ToolCode::Ok);
        let says = if query == Some("an a") {
            "Nothing loaded: a word needs 3 or more letters. Call one of the tools in \
             `not_loaded` by its name, or search with longer words."
        } else {
            "Nothing loaded. Call one of the tools in `not_loaded` by its name, or search with \
             words for what you need."
        };
        assert_eq!(resp.summary, says, "{query:?}");
        let data = resp.data.unwrap();
        assert!(data.loaded.is_empty(), "{query:?}");
        assert_eq!(
            data.not_loaded,
            ["web_fetch", "describe_image"],
            "an unlisted tool is not offered: {query:?}"
        );
        let (advertised, _) = request(&cap, &ctx, &defs).await;
        assert_eq!(advertised, ["read"], "{query:?} loaded nothing");
    }

    // A query that matches nothing is no dead end either.
    let resp = cap
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("compile kubernetes manifests".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(resp.code, capabilities_core::ToolCode::Ok);
    assert_eq!(
        resp.summary,
        "No tool matched \"compile kubernetes manifests\", and nothing loaded. Call one of the \
         tools in `not_loaded` by its name, or search with other words."
    );
    let data = resp.data.unwrap();
    assert!(data.loaded.is_empty());
    assert_eq!(data.not_loaded, ["web_fetch", "describe_image"]);
    let (advertised, _) = request(&cap, &ctx, &defs).await;
    assert_eq!(advertised, ["read"]);

    // The query a summary quotes is cut, whole characters only, so what to do
    // next survives the `MAX_SUMMARY_BYTES` a summary keeps.
    let long = "é".repeat(60);
    let resp = cap
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some(long.clone()),
            },
        )
        .await
        .unwrap();
    assert!(resp.summary.contains("…\""), "{}", resp.summary);
    assert!(
        resp.summary.ends_with("or search with other words."),
        "{}",
        resp.summary
    );

    // A matching query still loads.
    let resp = cap
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("fetch a url".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(resp.data.unwrap().loaded[0].name, "web_fetch");
    let (advertised, _) = request(&cap, &ctx, &defs).await;
    assert_eq!(advertised, ["read", "web_fetch"]);
}

/// With every tool already loaded, a query of any kind says there is nothing to
/// load. With only unlisted tools hidden, the answer is another one: nothing
/// can be listed, and a tool can still be called by its name.
#[tokio::test]
async fn an_empty_catalog_has_nothing_to_load() {
    let cap = ToolSearchCapability;
    let nothing = "No additional tools to load — everything is already available.";

    // No request has run: the catalog is empty.
    let ctx = CapabilityContext::detached();
    for query in [None, Some("fetch".to_string())] {
        let resp = cap
            .search_tools(ctx.clone(), SearchToolsArgs { query })
            .await
            .unwrap();
        assert_eq!(resp.summary, nothing);
        let data = resp.data.unwrap();
        assert!(data.loaded.is_empty() && data.not_loaded.is_empty());
    }

    // Only an unlisted tool is hidden: no worded query loads it, and it is
    // never offered by name.
    let ctx = CapabilityContext::detached();
    let defs = [def("read", false), def("mcp_list_servers", true).unlisted()];
    let _ = request(&cap, &ctx, &defs).await;
    let resp = cap
        .search_tools(ctx.clone(), SearchToolsArgs { query: None })
        .await
        .unwrap();
    assert_eq!(
        resp.summary,
        "Nothing loaded, and no tool can be listed. A tool can still be called by its name."
    );
    assert_ne!(resp.summary, nothing, "a tool is left to call");
    let data = resp.data.unwrap();
    assert!(data.loaded.is_empty() && data.not_loaded.is_empty());

    // A query that matches nothing says the same, with its words.
    let resp = cap
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("compile kubernetes".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        resp.summary,
        "No tool matched \"compile kubernetes\", and nothing loaded. No tool can be listed; a \
         tool can still be called by its name."
    );
    assert!(resp.data.unwrap().not_loaded.is_empty());
    let (advertised, _) = request(&cap, &ctx, &defs).await;
    assert_eq!(advertised, ["read"], "nothing loaded");

    // Words of its name do not load it; its exact name does.
    let resp = cap
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("mcp servers".into()),
            },
        )
        .await
        .unwrap();
    assert!(resp.data.unwrap().loaded.is_empty());
    let resp = cap
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("mcp_list_servers".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(resp.data.unwrap().loaded[0].name, "mcp_list_servers");
    let (advertised, _) = request(&cap, &ctx, &defs).await;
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

fn entry(name: &str, description: &str) -> CatalogEntry {
    CatalogEntry {
        name: name.into(),
        description: description.into(),
        listed: true,
        group: None,
    }
}

/// The names `find` loads, and the names it only names.
fn found(cat: &[CatalogEntry], query: &str) -> (Vec<String>, Vec<String>) {
    let found = find(cat, query);
    (
        found.loaded.into_iter().map(|e| e.name).collect(),
        found.named.into_iter().map(|e| e.name).collect(),
    )
}

fn loaded(cat: &[CatalogEntry], query: &str) -> Vec<String> {
    found(cat, query).0
}

/// A browser server's tools as the MCP capability names and describes them
/// (`mcp__<server>__<tool>`, "MCP `<server>` tool `<tool>`: <what it does>"):
/// thirty of them.
fn browser_server(server: &str) -> Vec<CatalogEntry> {
    [
        ("click", "Clicks on the provided element"),
        ("close_page", "Closes the page by its index. The last open page cannot be closed."),
        ("drag", "Drag an element onto another element"),
        ("emulate", "Emulates various features on the selected page"),
        ("evaluate_script", "Evaluate a JavaScript function inside the currently selected page. Returns the response as JSON so returned values have to JSON-serializable."),
        ("fill", "Type text into a input, text area or select an option from a <select> element."),
        ("fill_form", "Fill out multiple form elements at once"),
        ("get_console_message", "Gets a console message by its ID. You can get all messages by calling list_console_messages."),
        ("get_network_request", "Gets a network request by an optional reqid, if omitted returns the currently selected request in the DevTools Network panel."),
        ("handle_dialog", "If a browser dialog was opened, use this command to handle it"),
        ("hover", "Hover over the provided element"),
        ("lighthouse_audit", "Run a Lighthouse audit of the selected page"),
        ("list_console_messages", "List all console messages for the currently selected page since the last navigation."),
        ("list_network_requests", "List all requests for the currently selected page since the last navigation."),
        ("list_pages", "Get a list of pages open in the browser."),
        ("navigate_page", "Navigates the currently selected page to a URL."),
        ("new_page", "Creates a new page"),
        ("performance_analyze_insight", "Provides more detailed information on a specific Performance Insight of an insight set that was highlighted in the results of a trace recording."),
        ("performance_start_trace", "Starts a performance trace recording on the selected page. This can be used to look for performance problems and insights to improve the performance of the page."),
        ("performance_stop_trace", "Stops the active performance trace recording on the selected page."),
        ("press_key", "Press a key or key combination. Use this when other input methods like fill() cannot be used"),
        ("reload_page", "Reloads the selected page"),
        ("resize_page", "Resizes the selected page's window so that the page has specified dimension"),
        ("scroll", "Scroll the page or an element into view"),
        ("select_page", "Select a page as a context for future tool calls."),
        ("take_memory_snapshot", "Capture a heap snapshot of the selected page"),
        ("take_screenshot", "Take a screenshot of the page or element."),
        ("take_snapshot", "Take a text snapshot of the currently selected page based on the a11y tree. Always use the latest snapshot. Prefer taking a snapshot over taking a screenshot."),
        ("upload_file", "Upload a file through a provided element."),
        ("wait_for", "Wait for the specified text to appear on the selected page."),
    ]
    .iter()
    .map(|(tool, says)| {
        entry(
            &format!("mcp__{server}__{tool}"),
            &format!("MCP `{server}` tool `{tool}`: {says}"),
        )
    })
    .collect()
}

/// The hidden tools of a real request, with their real descriptions: the
/// built-in deferred tools, and the MCP management tools that are deferred but
/// listed when a server is configured.
fn builtin_catalog() -> Vec<CatalogEntry> {
    vec![
        entry(
            "ast_search",
            "Structural code search with an ast-grep pattern. The pattern is written as code of `language`, with `$NAME` for one node and `$$$` for any number of them. Examples: `fn $NAME($$$) { $$$ }` (Rust functions), `class $NAME:` (Python classes), `export function $NAME` (TypeScript exports). For a plain name or string use `text_search`.",
        ),
        entry(
            "detect_languages",
            "Identify the programming languages and package or build ecosystems across the workspace. Use this to understand the project's tech stack and build tools.",
        ),
        entry(
            "history_lookup",
            "Look up what already happened in this session. It finds the last failed command, the last passing test run, the events that touched a file, or the events that hold a text. Use it to recover a fact after earlier output was dropped, not to search the code.",
        ),
        entry(
            "web_fetch",
            "Fetch a web page by URL and return its text. HTML comes back as markdown, JSON in a code block, plain text as it is; any other kind of file (a PDF, an image) is an error. Use it to read documentation or a page the user names. A page over 50000 characters is cut.",
        ),
        entry(
            "web_search",
            "Search the web for information. Use it for what the workspace cannot tell you.",
        ),
        entry(
            "use_skill",
            "Load a skill — a reusable procedural guide. Pass the skill name from the Skills list; optionally pass `file` to fetch a support file the skill references.",
        ),
        entry(
            "describe_image",
            "Look at an image file (png, jpg, jpeg, gif, webp) and answer a question about it, or describe it. Sends the image to the current model, so it works only when that model accepts image input. Use it to read a screenshot, a diagram, or a pasted error screenshot.",
        ),
        entry(
            "mcp_list_servers",
            "List the configured MCP servers and whether each is connected. Use it when an MCP tool fails or is missing.",
        ),
        entry(
            "mcp_list_resources",
            "List the resources (files, records) MCP servers offer to read. Read one with `mcp_read_resource`.",
        ),
        entry(
            "mcp_read_resource",
            "Read one MCP resource by its URI, taken from `mcp_list_resources`.",
        ),
        entry(
            "mcp_list_prompts",
            "List the prompt templates MCP servers offer. Render one with `mcp_get_prompt`.",
        ),
        entry(
            "mcp_get_prompt",
            "Render one MCP prompt template by name, taken from `mcp_list_prompts`, with its arguments.",
        ),
    ]
}

/// The built-in tools and a thirty-tool browser server named `chrome`.
fn full_catalog() -> Vec<CatalogEntry> {
    let mut cat = builtin_catalog();
    cat.extend(browser_server("chrome"));
    cat
}

/// The tokens of a name and a description, and what a word matches.
#[test]
fn words_match_tokens_by_plural_and_prefix_and_nothing_else() {
    assert_eq!(
        tokens("mcp__chrome__list_pages", true),
        ["mcp", "chrome", "list", "pages"]
    );
    assert_eq!(tokens("takeScreenshot", true), ["take", "screenshot"]);
    assert_eq!(tokens("takeScreenshot", false), ["takescreenshot"]);
    assert_eq!(
        tokens("Look at an image (png, jpg) — now.", false),
        ["look", "at", "an", "image", "png", "jpg", "now"]
    );
    assert_eq!(query_words("The web, THE page db"), ["the", "web", "page"]);

    // A trailing `s` on either side; a prefix only from 4 characters.
    assert!(word_matches("page", "pages"));
    assert!(word_matches("pages", "page"));
    assert!(word_matches("screen", "screenshot"));
    assert!(word_matches("data", "database"));
    assert!(!word_matches("web", "webp"));
    assert!(!word_matches("use", "user"));
    assert!(!word_matches("read", "already"));
    assert!(!word_matches("shot", "screenshot"));
    assert!(!word_matches("use", "skill"));
}

/// The rules of `find`, on small catalogs.
#[test]
fn find_scores_names_above_descriptions_and_loads_more_than_half_of_the_best() {
    let cat = vec![
        entry("history_lookup", "Find an earlier turn and its screenshot"),
        entry("take_screenshot", "Take a picture of the page"),
        entry("web_fetch", "Fetch a page"),
        entry("ast_search", "Search code by its syntax tree"),
    ];
    // take_screenshot: 2 (name) + 1 (page); the others: 1, not more than half
    // of 3, so they are named, best first, in the catalog's order.
    let (loaded, named) = found(&cat, "screenshot page");
    assert_eq!(loaded, ["take_screenshot"]);
    assert_eq!(named, ["history_lookup", "web_fetch"]);

    // Equal scores all load.
    let (loaded, named) = found(&cat, "page");
    assert_eq!(loaded, ["take_screenshot", "web_fetch"]);
    assert!(named.is_empty());

    // Exactly half of the best does not load; more than half does.
    let cat = vec![
        entry("alpha_one_two", "x"),
        entry("alpha_one", "y"),
        entry("alpha", "z"),
        entry("beta", "w"),
        entry("gamma", "v"),
        entry("delta", "u"),
    ];
    // 4, 4 and 2 (a half of the best): the last is named.
    let (loaded, named) = found(&cat, "alpha one");
    assert_eq!(loaded, ["alpha_one_two", "alpha_one"]);
    assert_eq!(named, ["alpha"]);
    // 6 and 4 (more than half): both load, and 2 is named.
    let (loaded, named) = found(&cat, "alpha one two");
    assert_eq!(loaded, ["alpha_one_two", "alpha_one"]);
    assert_eq!(named, ["alpha"]);
}

/// A word that matches more than half of the catalog is common and ignored;
/// with fewer than two tools none is.
#[test]
fn a_common_word_is_ignored_unless_nothing_else_scores() {
    let cat = vec![
        entry("page_open", "Open a page in the browser"),
        entry("page_click", "Click on a page in the browser"),
        entry("page_close", "Close a page in the browser"),
        entry("web_fetch", "Fetch a page"),
    ];
    // "browser" is in three of four descriptions and no name: common. It is
    // ignored, and with nothing else to score by, a name token is all that
    // is left, so nothing loads.
    assert!(loaded(&cat, "browser").is_empty());
    // "page" is common (all four) but in three names: with nothing else, it
    // finds them by name, and by name only.
    assert_eq!(
        loaded(&cat, "page"),
        ["page_open", "page_click", "page_close"]
    );
    // A common word beside a scoring one is ignored.
    assert_eq!(loaded(&cat, "browser fetch"), ["web_fetch"]);
    // Exactly half is not common: two of four descriptions still count.
    let cat = vec![
        entry("alpha", "Does one thing in the browser"),
        entry("beta", "Does another in the browser"),
        entry("gamma", "Does a third"),
        entry("delta", "Does a fourth"),
    ];
    assert_eq!(loaded(&cat, "browser"), ["alpha", "beta"]);

    // One tool hidden: nothing is common.
    let cat = vec![entry("web_fetch", "Fetch a page the user names")];
    assert_eq!(loaded(&cat, "the user"), ["web_fetch"]);
    assert!(loaded(&cat, "kubernetes").is_empty());
    assert!(loaded(&[], "the user").is_empty());
}

/// A query that is exactly a hidden tool's name loads that tool and nothing
/// else, however its words would have matched.
#[test]
fn an_exact_name_wins() {
    let cat = full_catalog();
    for query in [
        "use_skill",
        "`use_skill`",
        "  use_skill ",
        "mcp__chrome__take_screenshot",
        "mcp_read_resource",
    ] {
        let (loaded, named) = found(&cat, query);
        assert_eq!(loaded.len(), 1, "{query}: {loaded:?}");
        assert!(named.is_empty(), "{query}: {named:?}");
        assert_eq!(loaded[0], query.trim().trim_matches('`'));
    }
}

/// The queries a model sends, on the catalog of a real request: the built-in
/// deferred tools, the MCP management tools of a configured server, and a
/// browser server of thirty tools.
#[test]
fn the_acceptance_queries_on_a_real_catalog() {
    let cat = full_catalog();
    let loads = |query: &str| loaded(&cat, query);

    // The web, and the tool that fetches a page.
    assert_eq!(loads("read the web page"), ["web_fetch"]);
    assert_eq!(loads("search the web"), ["web_search"]);
    assert_eq!(loads("fetch the web page"), ["web_fetch"]);
    // The tools that scored, but not more than half of the best, are named.
    let (_, named) = found(&cat, "read the web page");
    assert_eq!(named[0], "web_search");
    // An image: `web_fetch` mentions one, `describe_image` is about them.
    assert_eq!(loads("image"), ["describe_image"]);
    assert_eq!(found(&cat, "image").1, ["web_fetch"]);
    // A screenshot: the browser tool whose name has the word scores 2, and
    // `describe_image`, which has it in its description, 1: not more than half.
    assert_eq!(loads("screenshot"), ["mcp__chrome__take_screenshot"]);
    assert_eq!(found(&cat, "screenshot").1[0], "describe_image");
    // Without a browser server the tool is `describe_image`.
    assert_eq!(loaded(&builtin_catalog(), "screenshot"), ["describe_image"]);
    // With a browser server "page" is a browser word: its page tools load.
    let page = loads("the page");
    assert!(
        page.contains(&"mcp__chrome__list_pages".to_string()),
        "{page:?}"
    );
    assert!(!page.contains(&"web_fetch".to_string()), "{page:?}");
    assert_eq!(loaded(&builtin_catalog(), "the page"), ["web_fetch"]);
    // "the" is in more than half of the descriptions, and finds nothing.
    assert!(loads("the").is_empty());
    assert_eq!(found(&cat, "the").1, Vec::<String>::new());
    // "use" is in `use_skill`'s name and in the descriptions of fewer than half
    // of the 42 tools, so with the browser server it is not common: it scores
    // for `use_skill`. Without the browser server more than half of the 12
    // descriptions hold it and it is ignored.
    let builtin = builtin_catalog();
    assert_eq!(
        loaded(&builtin, "use a screenshot"),
        loaded(&builtin, "screenshot")
    );
    assert_eq!(loaded(&builtin, "use the"), ["use_skill"]);
    assert!(loads("use a screenshot").contains(&"use_skill".to_string()));
    // A plural reaches a singular, in a description and in a name.
    let pages = loads("pages");
    assert!(
        pages.contains(&"mcp__chrome__list_pages".to_string()),
        "{pages:?}"
    );
    assert!(pages.len() <= MAX_LOADED_PER_SEARCH, "{pages:?}");
    // A word of the description reaches the tool by its meaning.
    assert_eq!(loads("fetch documentation"), ["web_fetch"]);
    assert!(loads("find where a function is defined").len() <= MAX_LOADED_PER_SEARCH);
    // A server's name alone finds its tools: the best eight, the rest named.
    let (chrome, named) = found(&cat, "chrome");
    assert_eq!(chrome.len(), MAX_LOADED_PER_SEARCH, "{chrome:?}");
    assert_eq!(named.len(), 30 - MAX_LOADED_PER_SEARCH, "{named:?}");
    assert!(chrome
        .iter()
        .chain(&named)
        .all(|n| n.starts_with("mcp__chrome__")));
    // With a word that names one of them, that one.
    assert_eq!(loads("chrome navigate"), ["mcp__chrome__navigate_page"]);
    // Too short a word is no word.
    assert!(loads("db").is_empty());
}

/// A query word of fewer than 3 characters is dropped, and a query made only
/// of them says so.
#[tokio::test]
async fn a_query_of_short_words_says_a_word_needs_three_letters() {
    let cap = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let mut defs = vec![def("read", false)];
    defs.extend(
        builtin_catalog()
            .into_iter()
            .map(|e| ToolDef::new(e.name, e.description, serde_json::json!({})).deferred()),
    );
    let _ = request(&cap, &ctx, &defs).await;
    let resp = cap
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("db".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        resp.summary,
        "Nothing loaded: a word needs 3 or more letters. Call one of the tools in `not_loaded` \
         by its name, or search with longer words."
    );
    assert!(resp.summary.len() <= capabilities_core::MAX_SUMMARY_BYTES);
    let data = resp.data.unwrap();
    assert!(data.loaded.is_empty());
    assert_eq!(data.not_loaded.len(), builtin_catalog().len());
}

/// A query is not split at camelCase (only names are): `GitHub` is `github`,
/// and finds a server named `github`.
#[test]
fn a_query_in_camel_case_finds_a_server_by_its_name() {
    let mut cat = builtin_catalog();
    cat.extend(
        ["create_issue", "list_pull_requests", "get_file"]
            .iter()
            .map(|tool| {
                entry(
                    &format!("mcp__github__{tool}"),
                    &format!("MCP `github` tool `{tool}`: Works on a repository"),
                )
            }),
    );
    let github = loaded(&cat, "GitHub");
    assert_eq!(github.len(), 3, "{github:?}");
    assert!(github.iter().all(|name| name.starts_with("mcp__github__")));
    assert_eq!(loaded(&cat, "github"), github);
    // A tool name is still split: `takeScreenshot` is `take` and `screenshot`.
    assert_eq!(
        query_words("GitHub takeScreenshot"),
        ["github", "takescreenshot"]
    );
}

/// Only the first 16 distinct words of a query are used, so a pasted file as
/// the `query` costs no more than a sentence.
#[test]
fn only_the_first_sixteen_words_of_a_query_are_used() {
    let pasted = (0..5_000)
        .map(|i| format!("word{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let words = query_words(&pasted);
    assert_eq!(words.len(), MAX_QUERY_WORDS);
    assert_eq!(words[0], "word0");
    assert_eq!(words[15], "word15");
    // Repeated words are one word.
    assert_eq!(query_words(&"alpha ".repeat(5_000)), ["alpha"]);

    let mut cat = builtin_catalog();
    cat.push(entry("zebra_tool", "Stripes"));
    let early = format!("zebra {pasted}");
    assert_eq!(loaded(&cat, &early), ["zebra_tool"]);
    // The 17th word is not used.
    let late = (0..MAX_QUERY_WORDS)
        .map(|i| format!("word{i}"))
        .chain(["zebra".to_string()])
        .collect::<Vec<_>>()
        .join(" ");
    assert!(loaded(&cat, &late).is_empty());
}

/// An unlisted tool takes no part in a worded search: not by a word of its
/// name, not of its description, and it is not counted in the catalog's size.
/// Its exact name loads it.
#[test]
fn an_unlisted_tool_is_found_by_its_exact_name_only() {
    let mut cat = vec![
        entry("web_fetch", "Fetch a page"),
        entry("describe_image", "Look at an image"),
        entry("history_lookup", "Look up the session"),
        entry("use_skill", "Load a skill"),
    ];
    let mut unlisted = entry(
        "mcp_list_resources",
        "List the resources (files, records) MCP servers offer to read.",
    );
    unlisted.listed = false;
    cat.push(unlisted);
    // A word of its description or of its name does not reach it.
    assert!(loaded(&cat, "records").is_empty());
    assert!(loaded(&cat, "files").is_empty());
    assert!(loaded(&cat, "resources").is_empty());
    assert!(loaded(&cat, "show files").is_empty());
    // "list the files" loads no unlisted tool, and does not lose the tools it
    // names to one: a listed tool that holds "list" and "files" is the one found.
    cat.push(entry("find_files", "List the files of a folder"));
    assert_eq!(loaded(&cat, "list the files"), ["find_files"]);
    // Its exact name loads it, and nothing else.
    assert_eq!(loaded(&cat, "mcp_list_resources"), ["mcp_list_resources"]);
    assert_eq!(
        loaded(&cat, " `mcp_list_resources` "),
        ["mcp_list_resources"]
    );
    // A listed tool with the same name and description is found by words.
    cat[4].listed = true;
    assert_eq!(loaded(&cat, "records"), ["mcp_list_resources"]);
}

/// A tool catalog of `count` tools of a server named `big`.
fn big_server(count: usize) -> Vec<ToolDef> {
    (0..count)
        .map(|i| {
            ToolDef::new(
                format!("mcp__big__tool_{i:03}"),
                format!("MCP `big` tool `tool_{i:03}`: Does thing {i}"),
                serde_json::json!({}),
            )
            .deferred()
        })
        .collect()
}

/// The summary of a load names no tool (they are in `data.loaded`): it says how
/// many loaded and how many more matched, and fits the `MAX_SUMMARY_BYTES` a
/// summary keeps, whatever the names.
#[tokio::test]
async fn the_summary_of_a_load_lists_no_names_and_fits_its_cut() {
    let cap = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let long = |i: usize| format!("mcp__srv__{}_{i}", "n".repeat(50));
    let mut defs = vec![def("read", false)];
    for i in 0..8 {
        defs.push(
            ToolDef::new(
                long(i),
                format!("MCP `srv` tool: Thing {i}"),
                serde_json::json!({}),
            )
            .deferred(),
        );
    }
    defs.extend(
        builtin_catalog()
            .into_iter()
            .map(|e| ToolDef::new(e.name, e.description, serde_json::json!({})).deferred()),
    );
    let _ = request(&cap, &ctx, &defs).await;
    let resp = cap
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("srv".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(resp.summary, "Loaded 8 tool(s), callable now.");
    let data = resp.data.unwrap();
    assert_eq!(data.loaded.len(), 8);
    assert!(data.loaded.iter().all(|t| t.name.len() >= 60));
    assert!(!resp.summary.ends_with('…'));

    // More matched than loaded: the count, in a summary that fits.
    let ctx = CapabilityContext::detached();
    let _ = request(&cap, &ctx, &big_server(13)).await;
    let resp = cap
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("big".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        resp.summary,
        "Loaded 8 tool(s), callable now. 5 more matched and are named under `not_loaded`."
    );
    assert_eq!(resp.data.unwrap().not_loaded.len(), 5);
}

/// `not_loaded` holds at most 40 names in every answer, and the summary counts
/// the rest, so that the result of a search over a hundred tools is not spilled.
#[tokio::test]
async fn not_loaded_is_capped_and_the_result_stays_under_the_offload_threshold() {
    let cap = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let defs = big_server(130);
    let _ = request(&cap, &ctx, &defs).await;

    // 8 load, 122 matched too: 40 are named, 82 left out.
    let resp = cap
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("big".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        resp.summary,
        "Loaded 8 tool(s), callable now. 122 more matched; `not_loaded` names the first 40 \
         (and 82 more)."
    );
    let json = resp.to_json();
    let data = resp.data.unwrap();
    assert_eq!(data.loaded.len(), 8);
    assert_eq!(data.not_loaded.len(), MAX_NAMED);
    assert!(
        json.len() < capabilities_core::spill::OFFLOAD_THRESHOLD,
        "{} bytes",
        json.len()
    );

    // Nothing matched: the listing of the names is capped too.
    let ctx = CapabilityContext::detached();
    let _ = request(&cap, &ctx, &defs).await;
    for (query, says) in [
        (
            Some("kubernetes"),
            "No tool matched \"kubernetes\", and nothing loaded. Call one of the tools in \
             `not_loaded` (and 90 more) by its name, or search with other words.",
        ),
        (
            None,
            "Nothing loaded. Call one of the tools in `not_loaded` (and 90 more) by its name, or \
             search with words for what you need.",
        ),
        (
            Some("db"),
            "Nothing loaded: a word needs 3 or more letters. Call one of the tools in \
             `not_loaded` (and 90 more) by its name, or search with longer words.",
        ),
    ] {
        let resp = cap
            .search_tools(
                ctx.clone(),
                SearchToolsArgs {
                    query: query.map(str::to_string),
                },
            )
            .await
            .unwrap();
        assert_eq!(resp.summary, says, "{query:?}");
        assert!(resp.summary.len() <= capabilities_core::MAX_SUMMARY_BYTES);
        let json = resp.to_json();
        assert_eq!(resp.data.unwrap().not_loaded.len(), MAX_NAMED);
        assert!(json.len() < capabilities_core::spill::OFFLOAD_THRESHOLD);
    }
}

/// Through the handler: what loads is advertised on the next request, and the
/// other tools that scored are named.
#[tokio::test]
async fn a_search_loads_one_tool_and_names_the_others_that_scored() {
    let cap = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let mut defs = vec![def("read", false)];
    defs.extend(
        full_catalog()
            .into_iter()
            .map(|e| ToolDef::new(e.name, e.description, serde_json::json!({})).deferred()),
    );
    let _ = request(&cap, &ctx, &defs).await;

    let resp = cap
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("the THE".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        resp.summary,
        "No tool matched \"the THE\", and nothing loaded. Call one of the tools in \
         `not_loaded` (and 2 more) by its name, or search with other words."
    );
    let data = resp.data.unwrap();
    assert!(data.loaded.is_empty());
    assert_eq!(data.not_loaded.len(), MAX_NAMED);
    let (advertised, _) = request(&cap, &ctx, &defs).await;
    assert_eq!(advertised, ["read"]);

    let resp = cap
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("read the web page".into()),
            },
        )
        .await
        .unwrap();
    assert!(resp.summary.contains("more matched"), "{}", resp.summary);
    let data = resp.data.unwrap();
    let loaded: Vec<&str> = data.loaded.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(loaded, ["web_fetch"]);
    assert!(data.not_loaded.contains(&"web_search".to_string()));
    let (advertised, _) = request(&cap, &ctx, &defs).await;
    assert_eq!(advertised, ["read", "web_fetch"]);
}
