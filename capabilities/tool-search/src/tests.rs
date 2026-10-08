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
        },
        CatalogEntry {
            name: "describe_image".into(),
            description: "Analyze an image".into(),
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
}

#[test]
fn discovery_note_lists_hidden_or_none() {
    assert!(discovery_note(&[]).is_none());
    let note = discovery_note(&[CatalogEntry {
        name: "web_fetch".into(),
        description: "Fetch a URL and return its content.".into(),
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

/// The discovery note a request would carry, with `tools` on offer.
async fn note_in_request(
    cap: &ToolSearchCapability,
    ctx: &CapabilityContext,
    tools: &[ToolDef],
) -> String {
    let mut messages = Vec::new();
    let mut suffix = String::new();
    let mut defs = tools.to_vec();
    let mut edit = RequestEdit {
        messages: &mut messages,
        system_suffix: &mut suffix,
        tool_defs: &mut defs,
    };
    cap.before_request(ctx, &mut edit).await;
    suffix
}

/// Loading a tool mid-turn must not change the system text: the note is the
/// one the turn began with, and the next turn's drops the tool.
#[tokio::test]
async fn the_note_does_not_change_inside_a_turn() {
    let cap = ToolSearchCapability;
    let ctx = CapabilityContext::detached();
    let tools = [def("read", false), def("web_fetch", true)];
    let first = note_in_request(&cap, &ctx, &tools).await;
    assert!(first.contains("web_fetch"));

    cap.search_tools(
        ctx.clone(),
        SearchToolsArgs {
            query: "fetch a url".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(note_in_request(&cap, &ctx, &tools).await, first);

    cap.after_turn(&ctx).await;
    assert_eq!(note_in_request(&cap, &ctx, &tools).await, "");
}
