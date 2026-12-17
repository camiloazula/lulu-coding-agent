//! Where a search result lands: the field, its server or provider, and the keyboard.

use super::*;

/// Whether the element `id` lies whole inside the page `page`'s box.
fn in_view(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
    page: &'static str,
) -> bool {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, _| {
        let (row, page) = (window.find(id).bounds(), window.find(page).bounds());
        page.top() <= row.top() && row.bottom() <= page.bottom()
    })
    .unwrap()
}

/// Whether the element the search aimed at was drawn, and lies whole inside
/// the page `page`'s box: found on the page, marked, and in view.
fn landed_in(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    settings: &Entity<SettingsSheet>,
    page: &'static str,
) -> bool {
    assert!(
        cx.update(|cx| settings.read(cx).marked()),
        "the element was found on the page and marked"
    );
    let aimed = cx
        .update(|cx| settings.read(cx).marked_bounds())
        .expect("the page laid the element out");
    cx.update_window(handle.into(), |_, window, _| {
        let page = window.find(page).bounds();
        page.top() <= aimed.top() && aimed.bottom() <= page.bottom()
    })
    .unwrap()
}

/// Whether the text box `key` has the keyboard.
fn has_keyboard(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    settings: &Entity<SettingsSheet>,
    key: &str,
) -> bool {
    let input = cx.update(|cx| settings.read(cx).input_of(key)).unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        gpui_kit::Focusable::focus_handle(&input, cx).is_focused(window)
    })
    .unwrap()
}

/// The search finds every row a page draws (`app.md` §10), and `enter` takes
/// the sheet to it: a switch row scrolled into view and marked, a text box
/// given the keyboard, a provider's form, a capability and its settings.
pub(crate) fn search_finds_every_setting_and_enter_goes_to_it(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = whole_config();
    cfg.set_effort(&name("Local Ollama"), "high");
    let (backend, saver) = with_sample_registry(&cfg, dir.path());
    saver.with_docs(|cfg, global, writer| {
        agent::mcp_config::add_server(cfg, global, writer, agent::mcp_config::HTTP);
    });
    let registry = backend.integrations.as_ref().unwrap().registry.clone();
    let (handle, settings) = open_settings(&mut cx, backend, Show::section(NavSection::Providers));
    frame(&mut cx, handle);

    lands_on_rows_of_the_app_pages(&mut cx, handle, &settings);
    lands_in_the_model_pages(&mut cx, handle, &settings);
    lands_on_a_server(&mut cx, handle, &settings, &saver.global());
    lands_on_a_capability(&mut cx, handle, &settings, &saver.config(), &registry);
    finds_no_value(&mut cx, handle, &settings);
}

/// A row of the App pages: a switch row and a text box far down a long page.
fn lands_on_rows_of_the_app_pages(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    settings: &Entity<SettingsSheet>,
) {
    // A switch row of a page that fits: `sound` finds it under its section
    // and `enter` opens the page with the row marked and in view.
    go_to(cx, handle, settings, "sound", NavSection::Editor, "Sound");
    assert!(in_view(cx, handle, "editor-sound", "editor"));
    assert!(landed_in(cx, handle, settings, "editor"));

    // A text box far down a long page: the page scrolls to it and the box
    // has the keyboard.
    go_to(
        cx,
        handle,
        settings,
        "experiment",
        NavSection::Logs,
        "Experiment ID",
    );
    assert!(in_view(cx, handle, "telemetry-experiment", "logs"));
    assert!(landed_in(cx, handle, settings, "logs"));
    assert!(
        has_keyboard(cx, handle, settings, "a.experiment"),
        "the box has the keyboard"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        assert!(settings.read(cx).editing(window, cx));
    })
    .unwrap();
    press(cx, handle, "escape");
    cx.update(|cx| assert!(settings::current(cx).is_some(), "esc left the box"));
}

/// The Model pages: a provider form's field, a provider by its name, and an
/// Effort group.
fn lands_in_the_model_pages(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    settings: &Entity<SettingsSheet>,
) {
    // The provider form's field: `api key` finds it, and the box takes the
    // keyboard.
    go_to(
        cx,
        handle,
        settings,
        "api key",
        NavSection::Providers,
        "API key",
    );
    assert!(has_keyboard(cx, handle, settings, "p.key"));
    assert!(in_view(cx, handle, "provider-key", "provider-form"));
    assert!(landed_in(cx, handle, settings, "provider-form"));

    // A provider is found by its name and opens its form.
    go_to(cx, handle, settings, "groq", NavSection::Providers, "Groq");
    assert_eq!(value_of(cx, settings, "p.name"), "Groq");

    // The Effort page's groups, drawn for the default model.
    go_to(
        cx,
        handle,
        settings,
        "thinking",
        NavSection::Effort,
        "Thinking",
    );
    assert!(landed_in(cx, handle, settings, "effort"));
}

/// An MCP server of `global_cfg` by its name, then a field of its form.
fn lands_on_a_server(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    settings: &Entity<SettingsSheet>,
    global_cfg: &Config,
) {
    // An MCP server by its name, and a field of its form: the form opens.
    let id = agent::mcp_config::server_ids(global_cfg).remove(0);
    go_to(cx, handle, settings, &id, NavSection::Mcp, &id);
    assert!(cx
        .update_window(handle.into(), |_, window, _| {
            window.try_find("mcp.primary").is_some()
        })
        .unwrap());
    go_to(
        cx,
        handle,
        settings,
        "bearer token",
        NavSection::Mcp,
        "Bearer token",
    );
    assert!(has_keyboard(cx, handle, settings, "i.mcp.token"));
    assert!(landed_in(cx, handle, settings, "mcp-form"));
}

/// A capability of `cfg` that `registry` lists, by its name, then two
/// of its settings.
fn lands_on_a_capability(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    settings: &Entity<SettingsSheet>,
    cfg: &Config,
    registry: &agent::capabilities_core::Registry,
) {
    // A capability by its name is marked on its page and in view.
    let nodes = agent::capability_rows::build_rows(cfg, registry);
    let capability = nodes
        .iter()
        .find_map(|node| match node {
            agent::capability_rows::CapabilityRow::Capability {
                level: 0,
                capability,
            } => Some(capability.name.clone()),
            _ => None,
        })
        .expect("the registry lists a capability");
    go_to(
        cx,
        handle,
        settings,
        &capability,
        NavSection::Capabilities,
        &capability,
    );
    assert!(landed_in(cx, handle, settings, "capabilities"));
    // A setting of a capability that is not a slot's: landing on it opens the
    // capability's settings under its row (closed until now) and puts its box
    // in view, with the keyboard; a switch of them is marked and in view.
    let show = go_to(
        cx,
        handle,
        settings,
        "sample folder",
        NavSection::Capabilities,
        "Sample folder",
    );
    let settings::SettingsTarget::Row(spot) = show.place else {
        panic!("a row");
    };
    assert!(
        matches!(spot.needs, settings::Needs::Expanded(_)),
        "landing expands it"
    );
    assert!(landed_in(cx, handle, settings, "capabilities"));
    assert!(has_keyboard(cx, handle, settings, "i.set:sample/folder"));
    go_to(
        cx,
        handle,
        settings,
        "fast mode",
        NavSection::Capabilities,
        "Fast mode",
    );
    assert!(landed_in(cx, handle, settings, "capabilities"));
}

/// The search reads no value the sheet holds.
fn finds_no_value(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    settings: &Entity<SettingsSheet>,
) {
    // The sheet holds no value: `none` is what the palette shows for an empty
    // effort, and the effort is set here, so Reasoning is not a row it finds.
    cx.update_window(handle.into(), |_, window, cx| {
        settings.update(cx, |settings, cx| settings.set_search("none", window, cx));
    })
    .unwrap();
    frame(cx, handle);
    let rows = cx.update(|cx| settings.read(cx).found());
    assert!(
        rows.iter()
            .all(|hit| !(hit.section == NavSection::Effort && hit.row == "Reasoning")),
        "{rows:?}"
    );
}

/// A server's fields are tied to its transport: `headers` is an HTTP server's,
/// so it opens the HTTP server, whichever is open, and gives Headers the
/// keyboard; with only a stdio server it is not listed.
pub(crate) fn an_mcp_field_goes_to_a_server_of_its_transport(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let servers = |servers: serde_json::Value| {
        let mut cfg = board_config();
        cfg.capabilities.insert(
            agent::mcp_config::MCP_CAPABILITY.to_string(),
            agent::config::schema::CapabilityEntry {
                enabled: true,
                configurations: std::collections::HashMap::from([(
                    agent::mcp_config::CONFIG_SERVERS.to_string(),
                    servers,
                )]),
            },
        );
        cfg
    };
    let dir = tempfile::tempdir().unwrap();
    let (sheet_backend, _) = backend(
        &servers(serde_json::json!({
            "local": { "transport": "stdio", "command": "x", "env": { "KEPT": "in-env" } },
            "web": { "transport": "http", "url": "http://127.0.0.1:1/mcp",
                     "headers": { "X-Kept": "in-headers" } },
        })),
        dir.path(),
    );
    // The stdio server is the first and the one open.
    let (handle, settings) = open_settings(
        &mut cx,
        sheet_backend,
        Show {
            section: Some(NavSection::Mcp),
            place: settings::SettingsTarget::Server("local".to_string()),
        },
    );
    frame(&mut cx, handle);
    assert_eq!(value_of(&mut cx, &settings, "i.mcp.map"), "KEPT=in-env");
    go_to(
        &mut cx,
        handle,
        &settings,
        "headers",
        NavSection::Mcp,
        "Headers",
    );
    assert_eq!(
        value_of(&mut cx, &settings, "i.mcp.map"),
        "X-Kept=in-headers",
        "the HTTP server's form is open, not the stdio one's Env"
    );
    assert!(has_keyboard(&mut cx, handle, &settings, "i.mcp.map"));
    assert!(landed_in(&mut cx, handle, &settings, "mcp-form"));
    // `env` is the stdio server's: the form goes back to it.
    go_to(&mut cx, handle, &settings, "env", NavSection::Mcp, "Env");
    assert_eq!(value_of(&mut cx, &settings, "i.mcp.map"), "KEPT=in-env");
    assert!(has_keyboard(&mut cx, handle, &settings, "i.mcp.map"));
    // A field both transports have is the open server's, whichever it is.
    go_to(
        &mut cx,
        handle,
        &settings,
        "trusted",
        NavSection::Mcp,
        "Trusted",
    );
    assert_eq!(value_of(&mut cx, &settings, "i.mcp.map"), "KEPT=in-env");

    // With only a stdio server, Headers is not a row the sheet can show.
    let dir = tempfile::tempdir().unwrap();
    let (sheet_backend, _) = backend(
        &servers(serde_json::json!({ "local": { "transport": "stdio", "command": "x" } })),
        dir.path(),
    );
    let (handle, settings) = open_settings(&mut cx, sheet_backend, Show::section(NavSection::Mcp));
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        settings.update(cx, |settings, cx| {
            settings.set_search("headers", window, cx);
        });
    })
    .unwrap();
    let rows = cx.update(|cx| settings.read(cx).found());
    assert!(
        rows.iter()
            .all(|hit| hit.row != "Headers" && hit.row != "Headers from"),
        "{rows:?}"
    );
}

/// Strict tool calls is an OpenAI-protocol provider's: landing on it opens
/// one, though an Anthropic provider's form is up; with none in the config the
/// row is not listed.
pub(crate) fn strict_tool_calls_goes_to_an_openai_providers_form(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (sheet_backend, saver) = backend(&board_config(), dir.path());
    let (handle, settings) =
        open_settings(&mut cx, sheet_backend, Show::provider(name("anthropic")));
    frame(&mut cx, handle);
    assert_eq!(value_of(&mut cx, &settings, "p.name"), "anthropic");
    go_to(
        &mut cx,
        handle,
        &settings,
        "strict",
        NavSection::Providers,
        "Strict tool calls",
    );
    let open = value_of(&mut cx, &settings, "p.name");
    assert_ne!(open, "anthropic");
    assert_eq!(
        saver.config().protocol_of(&name(&open)),
        Some(BackendProtocol::OpenAi),
        "{open}'s form is up"
    );
    assert!(landed_in(&mut cx, handle, &settings, "provider-form"));
    // An OpenAI provider's form already up stays.
    cx.update_window(handle.into(), |_, window, cx| {
        settings.update(cx, |settings, cx| {
            settings.show(&Show::provider(name("Groq")), window, cx);
        });
    })
    .unwrap();
    go_to(
        &mut cx,
        handle,
        &settings,
        "strict",
        NavSection::Providers,
        "Strict tool calls",
    );
    assert_eq!(value_of(&mut cx, &settings, "p.name"), "Groq");

    // Only an Anthropic provider: the row is not listed.
    let mut only = Config::default();
    only.add_provider(
        name("anthropic"),
        ProviderConfig {
            protocol: Some(BackendProtocol::Anthropic),
            ..Default::default()
        },
    );
    let dir = tempfile::tempdir().unwrap();
    let (sheet_backend, _) = backend(&only, dir.path());
    let (handle, settings) =
        open_settings(&mut cx, sheet_backend, Show::section(NavSection::Providers));
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        settings.update(cx, |settings, cx| settings.set_search("strict", window, cx));
    })
    .unwrap();
    let rows = cx.update(|cx| settings.read(cx).found());
    assert!(
        rows.iter().all(|hit| hit.row != "Strict tool calls"),
        "{rows:?}"
    );
}

/// A new provider's draft (Add provider, with a name typed in) is never
/// replaced by landing: Strict tool calls lands in the draft when it speaks
/// the `OpenAI` protocol and is not listed when it does not, and no provider's
/// own row is listed over it.
pub(crate) fn landing_never_replaces_a_new_providers_draft(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (sheet_backend, _) = backend(&board_config(), dir.path());
    let (handle, settings) =
        open_settings(&mut cx, sheet_backend, Show::section(NavSection::Providers));
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("providers-add", cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    type_into(&mut cx, handle, &settings, "p.name", "Work");
    frame(&mut cx, handle);
    let found = |cx: &mut HeadlessAppContext, query: &str| {
        cx.update_window(handle.into(), |_, window, cx| {
            settings.update(cx, |settings, cx| settings.set_search(query, window, cx));
        })
        .unwrap();
        frame(cx, handle);
        cx.update(|cx| settings.read(cx).found())
    };

    // An OpenAI-protocol draft draws Strict tool calls: landing is in it.
    let rows = found(&mut cx, "strict");
    assert!(rows.iter().any(|hit| hit.row == "Strict tool calls"));
    go_to(
        &mut cx,
        handle,
        &settings,
        "strict",
        NavSection::Providers,
        "Strict tool calls",
    );
    assert_eq!(value_of(&mut cx, &settings, "p.name"), "Work", "the draft");
    assert!(landed_in(&mut cx, handle, &settings, "provider-form"));
    // No provider's own row is listed over the draft, and a field is.
    let rows = found(&mut cx, "groq");
    assert!(rows.iter().all(|hit| hit.row != "Groq"), "{rows:?}");
    assert!(found(&mut cx, "api key")
        .iter()
        .any(|hit| hit.row == "API key"));

    // The same draft as an Anthropic one draws no such row: it is not listed,
    // and nothing is there to replace the draft.
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("provider-protocol", cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("protocol-choice", BackendProtocol::Anthropic as usize), cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    let rows = found(&mut cx, "strict");
    assert!(
        rows.iter().all(|hit| hit.row != "Strict tool calls"),
        "{rows:?}"
    );
    press(&mut cx, handle, "enter");
    frame(&mut cx, handle);
    assert_eq!(value_of(&mut cx, &settings, "p.name"), "Work", "the draft");
}

/// Landing on a row whose text box exists but is not on the page (a box made
/// for the Providers page, a row of Defaults): the keyboard stays in the
/// search field, not in a box nobody sees.
pub(crate) fn landing_on_a_box_that_is_not_drawn_leaves_the_keyboard_in_the_search(
    mut cx: HeadlessAppContext,
) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (sheet_backend, _) = backend(&board_config(), dir.path());
    let (handle, settings) = open_settings(&mut cx, sheet_backend, Show::provider(name("Groq")));
    frame(&mut cx, handle);
    assert!(
        cx.update(|cx| settings.read(cx).input_of("p.key"))
            .is_some(),
        "the Providers page made the box"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        settings.update(cx, |settings, cx| {
            settings.show(
                &Show {
                    section: Some(NavSection::Defaults),
                    place: settings::SettingsTarget::Row(settings::PageRow {
                        id: "defaults-model".into(),
                        field: Some("p.key".to_string()),
                        needs: settings::Needs::Nothing,
                    }),
                },
                window,
                cx,
            );
        });
    })
    .unwrap();
    frame(&mut cx, handle);
    assert!(
        !has_keyboard(&mut cx, handle, &settings, "p.key"),
        "the box is not on the page"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        assert!(settings.read(cx).search_focused(window, cx));
    })
    .unwrap();
}
