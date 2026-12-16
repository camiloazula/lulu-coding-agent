//! What a request advertises: core and loaded tools, per session, and a dry run's apart.

use super::*;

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
    let names: Vec<&str> = defs.iter().map(|tool_def| tool_def.name.as_str()).collect();
    assert_eq!(
        names,
        ["read", "web_search"],
        "core + activated kept; hidden dropped"
    );
}

#[tokio::test]
async fn before_request_filters_and_search_tools_activates() {
    let capability = ToolSearchCapability;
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
        capability.before_request(&ctx, &mut edit).await;
    }
    assert_eq!(
        tools
            .iter()
            .map(|listed| listed.name.clone())
            .collect::<Vec<_>>(),
        ["read"]
    );
    assert!(suffix.contains("web_fetch"), "hidden tool surfaced by name");

    // Model loads it.
    let response = capability
        .search_tools(
            ctx.clone(),
            SearchToolsArgs {
                query: Some("fetch a url".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(response.data.unwrap().loaded.len(), 1);

    // Next request: now activated, so web_fetch is advertised.
    let mut tools2 = vec![def("read", false), def("web_fetch", true)];
    let mut suffix2 = String::new();
    {
        let mut edit = RequestEdit {
            messages: &mut messages,
            system_suffix: &mut suffix2,
            tool_defs: &mut tools2,
        };
        capability.before_request(&ctx, &mut edit).await;
    }
    assert!(
        tools2.iter().any(|listed| listed.name == "web_fetch"),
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
        capability.before_request(&ctx, &mut edit).await;
    }
    assert_eq!(
        tools3
            .iter()
            .map(|listed| listed.name.clone())
            .collect::<Vec<_>>(),
        ["read"],
        "session reset clears activated deferred tools"
    );
    assert!(suffix3.contains("web_fetch"));
}

#[tokio::test]
async fn dry_run_preview_does_not_replace_live_catalog() {
    let capability = ToolSearchCapability;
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
        capability.before_request(&ctx, &mut edit).await;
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
        capability.before_request(&preview_ctx, &mut edit).await;
    }
    assert!(preview_suffix.contains("image_describe"));
    assert_eq!(
        preview_tools
            .iter()
            .map(|listed| listed.name.clone())
            .collect::<Vec<_>>(),
        ["read"],
        "dry-run still filters the disposable preview tool list"
    );

    let no_preview_tool = capability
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

    let live_tool = capability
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
    let capability = ToolSearchCapability;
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
        capability.before_request(ctx, &mut edit).await;
    }

    capability
        .search_tools(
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
    capability.before_request(&ctx_one, &mut edit_one).await;

    let mut suffix_two = String::new();
    let mut tools_two = vec![def("read", false), def("web_fetch", true)];
    let mut edit_two = RequestEdit {
        messages: &mut messages,
        system_suffix: &mut suffix_two,
        tool_defs: &mut tools_two,
    };
    capability.before_request(&ctx_two, &mut edit_two).await;

    assert!(tools_one.iter().any(|listed| listed.name == "web_fetch"));
    assert_eq!(
        tools_two
            .iter()
            .map(|listed| listed.name.clone())
            .collect::<Vec<_>>(),
        ["read"],
        "activation in one session must not leak to another"
    );
}
