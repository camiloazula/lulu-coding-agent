//! An MCP server's settings: a bearer token masked and saved, a failed server and its test.

use super::*;

/// An HTTP server's bearer token has a box of its own, saved as the token
/// and drawn as the mask; the variable box takes a name and refuses a token,
/// with the words that point at the token's box.
pub(crate) fn an_http_servers_bearer_token_is_masked_and_saved(mut cx: HeadlessAppContext) {
    use agent::mcp_config::{self, REDACTED_VALUE};
    let dir = tempfile::tempdir().unwrap();
    let (backend, saver) = backend(&board_config(), dir.path());
    let id = saver.with_docs(|cfg, global, writer| {
        mcp_config::add_server(cfg, global, writer, mcp_config::HTTP)
    });
    let (handle, settings) = open_settings(&mut cx, backend, Show::section(NavSection::Mcp));
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("mcp-server", 0usize), cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    let token_of = |saver: &Arc<Saver>| {
        mcp_config::server_object(&saver.global(), &id)
            .and_then(|server| server.get("bearer_token").cloned())
    };
    assert_eq!(
        value_of(&mut cx, &settings, "i.mcp.token"),
        "",
        "no token yet"
    );

    // A token pasted into its box is saved, and the box shows the mask.
    type_into(&mut cx, handle, &settings, "i.mcp.token", "coco_pasted");
    frame(&mut cx, handle);
    assert_eq!(token_of(&saver), Some(serde_json::json!("coco_pasted")));
    assert_eq!(value_of(&mut cx, &settings, "i.mcp.token"), REDACTED_VALUE);
    cx.update_window(handle.into(), |_, window, _| {
        assert!(
            window.try_find("mcp.token").is_some(),
            "the token's row has an id of its own, whichever transport"
        );
    })
    .unwrap();

    // Leaving the mask as it is changes nothing; typing after it replaces.
    type_into(&mut cx, handle, &settings, "i.mcp.token", REDACTED_VALUE);
    assert_eq!(token_of(&saver), Some(serde_json::json!("coco_pasted")));
    type_into(
        &mut cx,
        handle,
        &settings,
        "i.mcp.token",
        &format!("{REDACTED_VALUE}coco_second"),
    );
    assert_eq!(token_of(&saver), Some(serde_json::json!("coco_second")));
    assert!(!format!("{:?}", saver.global()).contains("coco_second"));

    // A token in the variable's box is refused, and not repeated.
    type_into(&mut cx, handle, &settings, "i.mcp.secondary", "coco-third");
    let said = cx.update(|cx| settings.read(cx).status().cloned());
    assert_eq!(
        said,
        Some((
            settings::kit::Tone::Err,
            mcp_config::NOT_A_VARIABLE.to_string()
        ))
    );
    assert!(mcp_config::server_object(&saver.global(), &id)
        .unwrap()
        .get("bearer_token_env")
        .is_none());
    type_into(&mut cx, handle, &settings, "i.mcp.secondary", "COCO_TOKEN");
    assert_eq!(
        mcp_config::server_object(&saver.global(), &id).unwrap()["bearer_token_env"],
        serde_json::json!("COCO_TOKEN")
    );
}

/// A server that failed is marked in the list; its form says `Error` in the
/// status row, shows the capability's own words when that is pressed, and has
/// a Test button that asks again. Here a variable that is not set.
pub(crate) fn a_failed_server_is_marked_and_its_form_shows_and_tests_it(
    mut cx: HeadlessAppContext,
    out: &Path,
) {
    use agent::capabilities_core::Capability as _;
    use agent::mcp_config;
    const VARIABLE: &str = "LULU_APP_TEST_TOKEN_THAT_IS_NEVER_SET";
    // The capability reads its servers from the Lulu home's file.
    let home = crate::live::process_home();
    std::fs::write(
        home.join("config.yaml"),
        format!(
            "capabilities:\n  mcp:\n    configurations:\n      servers:\n        http-server:\n          \
             transport: http\n          url: http://127.0.0.1:1\n          bearer_token_env: {VARIABLE}\n"
        ),
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let storage = agent::StorageDirs::at(dir.path());
    let memory = Arc::new(capability_memory::MemoryCapability::in_storage(&storage));
    let mcp = capability_mcp::McpCapability::shared();
    let shared: [Arc<dyn agent::capabilities_core::Capability>; 2] = [memory, mcp.clone()];
    let registry = Arc::new(lulu_sdk::capabilities::registry(shared));
    let (mut backend, saver) = backend(&board_config(), dir.path());
    backend.integrations = Some(settings::Integrations {
        registry,
        mcp: mcp.clone(),
    });
    saver.with_docs(|cfg, global, writer| {
        let id = mcp_config::add_server(cfg, global, writer, mcp_config::HTTP);
        // The same server the capability reads from the home's file: a test
        // connects with what the window has saved.
        for (field, text) in [
            (mcp_config::ServerField::Primary, "http://127.0.0.1:1"),
            (mcp_config::ServerField::Secondary, VARIABLE),
        ] {
            mcp_config::save_field(&id, field, text, cfg, global, writer).unwrap();
        }
    });
    let started = mcp.clone();
    backend
        .bridge
        .block_on_for(std::time::Duration::from_secs(5), async move {
            started.configure(&Config::default());
        })
        .unwrap();
    let said = format!("error: bearer token env `{VARIABLE}` is not set");
    wait_until(&mut cx, "the server to fail", |_| {
        mcp.server_statuses()
            .first()
            .is_some_and(|server| server.status == said)
    });

    let raw_said = format!("bearer token env `{VARIABLE}` is not set");
    let (handle, _settings) = open_settings(&mut cx, backend, Show::section(NavSection::Mcp));
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        assert!(
            window.try_find(("mcp-server-faulty", 0usize)).is_some(),
            "the list marks the server"
        );
        assert!(
            window.try_find(("mcp-server-error", 0usize)).is_none(),
            "the list does not say why"
        );
        assert!(window.try_find("mcp-status").is_none(), "no form yet");
    })
    .unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("mcp-server", 0usize), cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        let status = window
            .try_find("mcp-status")
            .expect("the form has a status");
        assert_eq!(status.label(), Some(agent::present::SHOW_ERROR_LABEL));
        assert!(window.try_find("mcp-test").is_some(), "the form can test");
        assert!(
            window.try_find("mcp-raw-error").is_none(),
            "the error waits to be asked for"
        );
    })
    .unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("mcp-status", cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        let raw = window
            .try_find("mcp-raw-error")
            .expect("the error is shown");
        assert_eq!(raw.label(), Some(raw_said.as_str()));
    })
    .unwrap();
    save(&mut cx, handle, out, "app-settings-mcp-failed-dark");

    // A test of the server fails the same way, and says so beside the status.
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("mcp-test", cx);
    })
    .unwrap();
    wait_until(&mut cx, "the test to answer", |cx| {
        frame(cx, handle);
        cx.update_window(handle.into(), |_, window, _| {
            window
                .try_find("mcp-test")
                .is_some_and(|button| button.label() == Some(mcp_config::TEST_LABEL))
                && window.try_find("mcp-test-answer").is_some()
        })
        .unwrap()
    });
    cx.update_window(handle.into(), |_, window, _| {
        let raw = window
            .try_find("mcp-raw-error")
            .expect("the error is shown");
        assert_eq!(raw.label(), Some(raw_said.as_str()));
    })
    .unwrap();
    std::fs::remove_file(home.join("config.yaml")).ok();
}
