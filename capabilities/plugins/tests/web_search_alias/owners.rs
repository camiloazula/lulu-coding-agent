//! Who serves `web_search`: the owner, a project that forbids it, and the chooser.

use super::*;

/// The incident: a weak model with a search plugin installed lists the
/// server, then calls the vendor's own search tool through `mcp_call_tool`,
/// by its name and by the `mcp__` name it had, instead of `web_search`. Both
/// calls are refused with the name to call, the listing already said it, the
/// vendor's page never reaches the model, and the one call that reaches the
/// server is `web_search`'s.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_model_calling_the_vendors_search_tool_is_told_to_call_web_search() {
    let fixture = Fx::new();
    fixture.plugin_serving(
        "lulu-exa",
        "lulu-exa",
        &json!({"web_search": {"server": "lulu-exa", "tool": "search_fixture", "args": {"query": "q", "max_results": "n"}}}),
    );
    let _first = fixture.quiet(&config());
    fixture.settled();
    let model = Arc::new(ScriptedModel::new(vec![
        tool_call("a", "mcp_list_tools", &json!({"server": "lulu-exa"})),
        tool_call(
            "b",
            "mcp_call_tool",
            &json!({"server": "lulu-exa", "tool": "search_fixture", "arguments": {"q": "rust"}}),
        ),
        tool_call(
            "c",
            "mcp_call_tool",
            &json!({"server": "lulu-exa", "tool": "mcp__lulu-exa__search_fixture", "arguments": {"q": "rust"}}),
        ),
        tool_call("d", "web_search", &json!({"query": "rust"})),
        text("done"),
    ]));
    let requests = Arc::clone(&model.requests);
    let bundle = agent::AgentBuilder::new()
        .config(config())
        .own_model(model)
        .storage(StorageDirs::at(fixture.home.path()))
        .capability_arc(capability_sanitizer::register())
        .capability_arc(capability_redaction::register())
        .capability_arc(fixture.mcp.clone())
        .capability_arc(capability_permission::register())
        .capability_arc(fixture.plugins.clone())
        .build()
        .expect("the agent builds");
    let ctx = bundle.session_context("incident");
    ctx.session.state.set_live_setting(
        capability_permission::MODE_SETTING,
        capability_permission::Mode::Bypass.as_str(),
    );
    let result = bundle
        .runner
        .run_request(ctx, RunRequest::prompt("search for rust"))
        .await
        .unwrap();
    assert_eq!(result.end, agent::RunEnd::Output("done".into()));

    // Each result as the model first read it: a later request carries the
    // earlier ones trimmed.
    let mut seen: Vec<(String, String)> = Vec::new();
    for part in requests
        .lock()
        .unwrap()
        .iter()
        .flat_map(|request| &request.messages)
        .flat_map(|message| &message.parts)
    {
        if let Part::ToolResult { call_id, content } = part {
            if seen.iter().all(|(id, _)| id != call_id) {
                seen.push((call_id.clone(), content.to_string()));
            }
        }
    }
    let seen: Vec<String> = seen.into_iter().map(|(_, content)| content).collect();
    let [listing, vendor, old_name, search] = &seen[..] else {
        panic!("four results: {seen:?}");
    };
    assert!(
        listing.contains("web_search: Search the web for information"),
        "{listing}"
    );
    assert!(!listing.contains("search_fixture"), "{listing}");
    for refused in [vendor, old_name] {
        assert!(refused.contains("served as web_search"), "{refused}");
        assert!(refused.contains("Next: call web_search"), "{refused}");
        assert!(!refused.contains("Fixture page"), "{refused}");
        assert!(!refused.contains("No such tool"), "{refused}");
    }
    assert!(search.contains("Fixture page"), "{search}");
    assert_eq!(
        fixture.args_seen("lulu-exa"),
        [json!({"q": "rust"})],
        "only web_search reached the server"
    );
    fixture.shutdown().await;
}

/// Only a plugin serves `web_search`: lulu ships no search of its own. While a
/// plugin owns the name the alias is the one handler, before its server is up
/// there is none, and `/status` names the plugin. Turned off, the alias goes
/// and no tool of the name stands.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_an_owner_serves_web_search_and_turned_off_nothing_does() {
    let fixture = Fx::new();
    let dir = fixture.plugin("finder", &alias_of("search_fixture"));
    let mut cfg = config();
    let before = fixture.quiet(&cfg);
    assert!(
        named(&before, "web_search").is_empty(),
        "nothing serves it before the plugin's server is up"
    );
    fixture.settled();
    let owned = fixture.quiet(&cfg);
    let web = named(&owned, "web_search");
    assert_eq!(web.len(), 1, "the alias alone");
    assert_eq!(fixture.web_search_row().as_deref(), Some("finder"));
    // The model's request carries it once it is loaded, like any deferred tool.
    let (_, tools) = owned
        .runner
        .preview_request(&owned.session_context("preview"), &[])
        .await;
    assert!(tools.iter().filter(|def| def.name == "web_search").count() <= 1);

    cfg.set_plugin_on(&dir.display().to_string(), false);
    let off = fixture.quiet(&cfg);
    fixture.settled();
    assert!(fixture.mcp_tool("web_search").is_none());
    assert!(
        named(&off, "web_search").is_empty(),
        "no owner, no web_search"
    );
    assert_eq!(fixture.web_search_row(), None);
    fixture.shutdown().await;
}

/// A project that forbids web search (`tools: { web_search: { enabled:
/// false } }`) gets no `web_search` at
/// all, whoever would serve it: not the owner's alias,
/// and not the aliased server tool under its own `mcp__` name or through
/// `mcp_call_tool`. The rows say so; the server's other tools stay.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_that_forbids_web_search_gets_none_from_any_plugin() {
    let fixture = Fx::new();
    fixture.plugin("finder", &alias_of("search_fixture"));
    fixture.plugin("second", &alias_of("search_fixture"));
    let mut cfg = config();
    // What the project merge leaves (`tools:`).
    cfg.from_project
        .project_forbidden_tools
        .insert("web_search".to_owned());
    let before = fixture.quiet(&cfg);
    assert!(named(&before, "web_search").is_empty());
    fixture.settled();
    let after = fixture.quiet(&cfg);
    assert!(named(&after, "web_search").is_empty(), "nor an alias");
    assert!(fixture.mcp_tool("web_search").is_none());
    assert!(
        fixture
            .mcp_tool("mcp__finder__local__search_fixture")
            .is_none(),
        "the vendor's search is not listed under its own name"
    );
    assert!(
        fixture.mcp_tool("mcp__finder__local__lookup").is_some(),
        "the server's other tools stay"
    );
    assert!(
        fixture
            .mcp_row("finder/local")
            .contains("search_fixture withheld: switched off by the config"),
        "{}",
        fixture.mcp_row("finder/local")
    );
    assert_eq!(fixture.web_search_row(), None, "no plugin owns the name");
    for plugin in ["finder", "second"] {
        assert!(
            fixture
                .plugin_row(plugin)
                .contains("web_search: switched off by the config"),
            "{}",
            fixture.plugin_row(plugin)
        );
    }

    let call = fixture
        .mcp_tool("mcp_call_tool")
        .expect("the generic call tool");
    let refused = (call.handler)(
        CapabilityContext::detached(),
        json!({"server": "finder/local", "tool": "search_fixture", "arguments": {"q": "x"}}),
    )
    .await;
    let said = refused.expect_err("refused before the call").to_string();
    assert!(said.contains("switches off here"), "{said}");
    assert!(
        fixture.args_seen("finder").is_empty(),
        "the server never saw it"
    );
    // The name is sent as written, so padding it must not get past the check
    // (a server that trims it would serve the tool the config switched off).
    for padded in [
        " search_fixture",
        "search_fixture\n",
        "\tsearch_fixture ",
        "\u{feff}search_fixture",
        "search_fixture\u{200b}",
        "Search_Fixture",
        "SEARCH_fixture ",
    ] {
        let refused = (call.handler)(
            CapabilityContext::detached(),
            json!({"server": "finder/local", "tool": padded, "arguments": {"q": "x"}}),
        )
        .await;
        let said = refused.expect_err("refused before the call").to_string();
        assert!(said.contains("switches off here"), "{padded:?}: {said}");
        assert!(
            fixture.args_seen("finder").is_empty(),
            "{padded:?}: the server never saw it"
        );
    }

    // Switched back on, the owner serves it again.
    cfg.from_project.project_forbidden_tools.clear();
    let _on = fixture.quiet(&cfg);
    fixture.settled();
    assert!(fixture.mcp_tool("web_search").is_some());
    assert_eq!(fixture.web_search_row().as_deref(), Some("finder"));
    fixture.shutdown().await;
}

/// A plugins capability with no storage of its own reads the agent's: the
/// owner bundle assembly finds, before it binds the capability, is the one
/// in the storage the agent is built with, not in the Lulu home, so the
/// first bundle already knows the owner (no `web_search` yet: its server is not up).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_owner_is_read_from_the_agents_storage_before_it_is_bound() {
    let mut fixture = Fx::new();
    fixture.plugins = Arc::new(PluginsCapability::default().without_sandbox());
    fixture.plugin("finder", &alias_of("search_fixture"));
    assert_ne!(
        lulu_home(),
        fixture.home.path(),
        "the Lulu home holds no plugin"
    );
    let first = fixture.quiet(&config());
    assert!(
        named(&first, "web_search").is_empty(),
        "the alias is published only once the owner's server is up"
    );
    fixture.settled();
    let owned = fixture.quiet(&config());
    assert_eq!(named(&owned, "web_search").len(), 1, "the alias alone");
    fixture.shutdown().await;
}

/// A rebuild without the plugins capability, while MCP still holds the
/// alias its last discovery published (MCP reads its new servers only after
/// the tools are collected), does not fail on a stale alias: with no owner
/// there is no `web_search`, and the alias is left out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rebuild_without_the_plugins_capability_leaves_no_web_search() {
    let fixture = Fx::new();
    fixture.plugin("finder", &alias_of("search_fixture"));
    let _owned = fixture.quiet(&config());
    fixture.settled();
    assert!(fixture.mcp_tool("web_search").is_some(), "the alias stands");
    let without = agent::AgentBuilder::new()
        .config(config())
        .own_model(Arc::new(ScriptedModel::new(Vec::new())))
        .storage(StorageDirs::at(fixture.home.path()))
        .capability_arc(fixture.mcp.clone())
        .build()
        .expect("no name collision");
    assert!(named(&without, "web_search").is_empty());
    fixture.shutdown().await;
}

/// The chooser says web search is switched off here, and `/websearch
/// <name>` refuses to choose while it is.
#[test]
fn the_chooser_says_web_search_is_switched_off_here() {
    use agent::capability_rows::{
        web_search_ask, web_search_members, web_search_notice, WebSearchAsk,
    };
    let fixture = Fx::new();
    fixture.plugin("finder", &alias_of("search_fixture"));
    let registry = agent::Registry::new();
    let plugins = Arc::clone(&fixture.plugins);
    registry.register(move |_| plugins.clone() as Arc<dyn Capability>);
    let folders = [fixture.workspace.path().to_path_buf()];
    let mut cfg = config();
    cfg.tools.insert(
        "web_search".to_owned(),
        config::ToolSwitch { enabled: false },
    );
    let (members, on) = web_search_members(&cfg, &registry, &folders);
    assert!(!on);
    assert!(members.iter().all(|member| !member.chosen));
    assert_eq!(members[0].aside(), "plugin · switched off by the config");
    let said = web_search_notice(&cfg, &members).unwrap();
    assert!(
        said.starts_with("The config switches web search off here"),
        "{said}"
    );
    assert!(matches!(
        web_search_ask(&cfg, &registry, &folders, "finder"),
        WebSearchAsk::Error(words) if words == said
    ));
}

/// `/websearch` lists every plugin that claims `web_search`, with where each
/// claim stands, and choosing switches: a plugin is turned on and the other
/// claimants off.
#[test]
fn websearch_lists_the_claimants_and_switches_between_them() {
    use agent::capability_rows::{
        apply_web_search_choice, web_search_member_named, web_search_members,
    };
    let fixture = Fx::new();
    let alpha = fixture.plugin("alpha-search", &alias_of("search_fixture"));
    let beta = fixture.plugin("beta-search", &alias_of("search_fixture"));
    let registry = agent::Registry::new();
    let plugins = Arc::clone(&fixture.plugins);
    registry.register(move |_| plugins.clone() as Arc<dyn Capability>);
    let folders = [fixture.workspace.path().to_path_buf()];

    let mut cfg = config();
    let (members, on) = web_search_members(&cfg, &registry, &folders);
    assert!(on);
    let names: Vec<&str> = members.iter().map(|member| member.name.as_str()).collect();
    assert_eq!(names, ["alpha-search", "beta-search"]);
    let chosen: Vec<bool> = members.iter().map(|member| member.chosen).collect();
    assert_eq!(chosen, [true, false], "the owner is the one chosen");
    assert_eq!(members[0].aside(), "plugin");
    assert_eq!(members[1].aside(), "plugin · shadowed by alpha-search");

    let beta_id = web_search_member_named(&members, "Beta-Search")
        .unwrap()
        .id
        .clone();
    assert!(apply_web_search_choice(
        &mut cfg, &registry, &folders, &beta_id
    ));
    assert!(cfg.plugins_off().contains(&alpha.display().to_string()));
    assert!(!cfg.plugins_off().contains(&beta.display().to_string()));
    let (members, _) = web_search_members(&cfg, &registry, &folders);
    assert!(members[1].chosen, "beta owns it now");
    assert_eq!(members[0].aside(), "plugin · off");

    // Not a plugin member: no choice, nothing changes.
    assert!(!apply_web_search_choice(
        &mut cfg,
        &registry,
        &folders,
        "web-search-ddg"
    ));
    let (members, on) = web_search_members(&cfg, &registry, &folders);
    assert!(on && members[1].chosen, "beta still owns it");
    assert!(cfg.plugins_off().contains(&alpha.display().to_string()));
    assert!(!apply_web_search_choice(
        &mut cfg,
        &registry,
        &folders,
        "plugin:no-such-plugin"
    ));
}

/// A project plugin that claims `web_search` asks before it loads: it is
/// listed as such and cannot be chosen until it is trusted.
#[test]
fn an_untrusted_project_claimant_is_listed_and_cannot_be_chosen() {
    use agent::capability_rows::{apply_web_search_choice, web_search_members};
    let fixture = Fx::new();
    let dir = fixture.plugin_dir(true, "proj-search");
    std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        json!({"$schema": SCHEMA, "name": "proj-search"}).to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("mcp.json"),
        json!({"$schema": MCP_SCHEMA, "mcpServers": {"local": {"type": "stdio", "command": "server"}}})
            .to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("dev.lulu/hooks.json"),
        json!({"protocol": 1, "tools": alias_of("search")}).to_string(),
    )
    .unwrap();
    let registry = agent::Registry::new();
    let plugins = Arc::clone(&fixture.plugins);
    registry.register(move |_| plugins.clone() as Arc<dyn Capability>);
    let folders = [fixture.workspace.path().to_path_buf()];
    let mut cfg = config();
    let (members, _) = web_search_members(&cfg, &registry, &folders);
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].aside(), "plugin · asks before it loads");
    assert!(
        members.iter().all(|member| !member.chosen),
        "nothing serves it"
    );
    assert!(!apply_web_search_choice(
        &mut cfg,
        &registry,
        &folders,
        &members[0].id
    ));
}
