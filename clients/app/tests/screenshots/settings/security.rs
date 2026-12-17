//! The Security page: its boards, the sandbox's switches, and the commands that open a section.

use super::*;

/// The Security page's config: the board's, with its keyring service named, so
/// the Keys rows read the same on every machine.
fn security_config() -> Config {
    let mut cfg = whole_config();
    cfg.held_keys.keyring_service = Some("lulu-board".to_string());
    cfg
}

/// Settings › Security, two boards: the top (the sandbox's switches and the
/// permission mode) and, scrolled to its end, the guards, the protected
/// places and the keys (`app-settings-security`, `-guards`, `app.md` §10).
pub(crate) fn security_boards(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let dir = tempfile::tempdir().unwrap();
    let (backend, _) = with_registry(&security_config(), dir.path());
    let (handle, _settings) = open_settings(&mut cx, backend, Show::section(NavSection::Security));
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("security").is_some(), "the page is drawn");
    })
    .unwrap();
    save(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-settings-security", dark),
    );
    scroll_to_the_end(&mut cx, handle, "security");
    save(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-settings-security-guards", dark),
    );
}

/// The Security page's config with the sandbox switch off: the four settings
/// under it are saved and have no effect, so the page dims them
/// (`security_dormant_checks`, `app-settings-security-sandbox-off`).
fn security_sandbox_off_config() -> Config {
    use agent::capabilities_core::sandbox as keys;
    let mut cfg = security_config();
    cfg.set_capability_config_value(
        keys::CAPABILITY,
        keys::SANDBOX,
        serde_json::Value::Bool(false),
    );
    cfg
}

/// Settings › Security with Sandbox off (`app-settings-security-sandbox-off`,
/// `app.md` §10, §11): the top of the page, where the switch is off, the four
/// settings under it are dimmed with their saved values, and "Applies when
/// Sandbox is on." closes the group. (Where the platform has no sandbox its
/// settings are not listed, and the board is the page without them.)
pub(crate) fn security_sandbox_off_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let dir = tempfile::tempdir().unwrap();
    let (backend, _) = with_registry(&security_sandbox_off_config(), dir.path());
    let (handle, _settings) = open_settings(&mut cx, backend, Show::section(NavSection::Security));
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("security").is_some(), "the page is drawn");
        #[cfg(all(unix, not(lulu_no_sandbox)))]
        assert!(
            window.try_find(("security-footnote", 0usize)).is_some(),
            "the sandbox group says when its settings apply"
        );
    })
    .unwrap();
    save(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-settings-security-sandbox-off", dark),
    );
}

/// With Sandbox off the four settings under it do nothing: a press on a switch
/// saves nothing, the words say when they apply, and turning Sandbox on gives
/// the page back as saved, with no line. Where the platform has no sandbox
/// there is none of it.
#[cfg(all(unix, not(lulu_no_sandbox)))]
pub(crate) fn security_dormant_checks(mut cx: HeadlessAppContext) {
    use agent::capabilities_core::sandbox as keys;
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (backend, saver) = with_registry(&security_sandbox_off_config(), dir.path());
    let (handle, _settings) = open_settings(&mut cx, backend, Show::section(NavSection::Security));
    frame(&mut cx, handle);
    let id = |key: &str| format!("set:{}/{key}", keys::CAPABILITY);
    let saved = |saver: &Arc<Saver>, key: &str| {
        saver
            .global()
            .capability_config_value(keys::CAPABILITY, key)
            .cloned()
    };
    cx.update_window(handle.into(), |_, window, _| {
        assert!(
            window.try_find(("security-footnote", 0usize)).is_some(),
            "the group says when the dimmed settings apply"
        );
    })
    .unwrap();

    // A press on a dimmed switch changes nothing.
    assert_eq!(saved(&saver, keys::NETWORK), None);
    let network = (
        gpui_kit::ElementId::from("setting-switch"),
        id(keys::NETWORK),
    );
    cx.update_window(handle.into(), |_, window, cx| window.click(network, cx))
        .unwrap();
    frame(&mut cx, handle);
    assert_eq!(
        saved(&saver, keys::NETWORK),
        None,
        "the dimmed switch saved nothing"
    );

    // The sandbox's own switch is not dimmed: turned on, the line goes and the
    // switch under it answers again.
    let sandbox = (
        gpui_kit::ElementId::from("setting-switch"),
        id(keys::SANDBOX),
    );
    cx.update_window(handle.into(), |_, window, cx| window.click(sandbox, cx))
        .unwrap();
    frame(&mut cx, handle);
    assert_eq!(saved(&saver, keys::SANDBOX), Some(serde_json::json!(true)));
    cx.update_window(handle.into(), |_, window, _| {
        assert!(
            window.try_find(("security-footnote", 0usize)).is_none(),
            "with Sandbox on every setting applies, and the line goes"
        );
    })
    .unwrap();
    let network = (
        gpui_kit::ElementId::from("setting-switch"),
        id(keys::NETWORK),
    );
    cx.update_window(handle.into(), |_, window, cx| window.click(network, cx))
        .unwrap();
    frame(&mut cx, handle);
    assert_eq!(
        saved(&saver, keys::NETWORK),
        Some(serde_json::json!(false)),
        "the switch answers once Sandbox is on"
    );
}

#[cfg(any(not(unix), lulu_no_sandbox))]
pub(crate) fn security_dormant_checks(_cx: HeadlessAppContext) {}

/// The sandbox's switches are io's settings and are saved as such, the mode is
/// the Permissions page's, and the list of sections has the page.
pub(crate) fn security_checks(mut cx: HeadlessAppContext) {
    use lulu_app::facts::Facts;
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (backend, saver) = with_registry(&security_config(), dir.path());
    let (handle, settings) = open_settings(&mut cx, backend, Show::section(NavSection::Security));
    frame(&mut cx, handle);
    cx.update(|cx| assert_eq!(settings.read(cx).section(), NavSection::Security));

    // A switch is io's own setting, saved where the Capabilities page saves it.
    // Without a sandbox on this machine the page has no such switch.
    #[cfg(all(unix, not(lulu_no_sandbox)))]
    {
        use agent::capabilities_core::sandbox as keys;
        let network = |saver: &Arc<Saver>| {
            saver
                .global()
                .capability_config_value(keys::CAPABILITY, keys::NETWORK)
                .cloned()
        };
        assert_eq!(network(&saver), None, "nothing is saved yet");
        let switch = (
            gpui_kit::ElementId::from("setting-switch"),
            format!("set:{}/{}", keys::CAPABILITY, keys::NETWORK),
        );
        cx.update_window(handle.into(), |_, window, cx| window.click(switch, cx))
            .unwrap();
        frame(&mut cx, handle);
        assert_eq!(
            network(&saver),
            Some(serde_json::json!(false)),
            "the switch turned the network off, in io's settings"
        );
    }

    // A mode chosen here is the Permissions page's: the same saved default.
    let last = capability_permission::Mode::ALL.len() - 1;
    let chosen = capability_permission::Mode::ALL[last];
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("security-mode", last), cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    assert_eq!(Facts::new(saver.config(), None).mode(), chosen);

    // Where keys are kept is the user's own config's: choosing the row saves it,
    // does not rebuild the agent (it applies at the next start), and the choice
    // follows in the page. The rows are at the page's end.
    {
        use agent::config::KeyStore;
        scroll_to_the_end(&mut cx, handle, "security");
        assert_eq!(saver.global().key_store(), KeyStore::Keyring);
        let env = ("security-keys", KeyStore::Env as usize);
        cx.update_window(handle.into(), |_, window, cx| window.click(env, cx))
            .unwrap();
        frame(&mut cx, handle);
        assert_eq!(saver.global().key_store(), KeyStore::Env);
        assert_eq!(saver.config().key_store(), KeyStore::Env);
        let value = cx
            .update_window(handle.into(), |_, window, _| {
                window.find(env).value().map(ToString::to_string)
            })
            .unwrap();
        assert_eq!(value.as_deref(), Some("chosen"), "the row follows");
        cx.update(|cx| {
            let status = settings.read(cx).status().cloned();
            assert!(
                status.is_some_and(|(_, words)| words.contains("next start")),
                "it says when it applies"
            );
        });
        let keyring = ("security-keys", KeyStore::Keyring as usize);
        cx.update_window(handle.into(), |_, window, cx| window.click(keyring, cx))
            .unwrap();
        frame(&mut cx, handle);
        assert_eq!(
            saver.global().key_store,
            None,
            "the default leaves the file"
        );
    }

    open_section(&mut cx, handle, NavSection::Permissions);
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("permissions").is_some());
    })
    .unwrap();
}

/// io's row on Capabilities keeps the foreground budget, says where the
/// sandbox's settings went, and its button takes the person there. Where the
/// platform has no sandbox there is nothing to point to, and no button.
pub(crate) fn io_points_to_security_and_its_button_goes_there(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (backend, _saver) = with_registry(&security_config(), dir.path());
    let (handle, settings) =
        open_settings(&mut cx, backend, Show::section(NavSection::Capabilities));
    go_to(
        &mut cx,
        handle,
        &settings,
        "foreground seconds",
        NavSection::Capabilities,
        "Foreground seconds",
    );
    frame(&mut cx, handle);
    let button = (
        gpui_kit::ElementId::from("capability-security-open"),
        "io-local".to_string(),
    );
    let sandbox_switch = (
        gpui_kit::ElementId::from("setting-switch"),
        "set:io-local/sandbox".to_string(),
    );
    let (has_button, has_switch) = cx
        .update_window(handle.into(), |_, window, _| {
            (
                window.try_find(button.clone()).is_some(),
                window.try_find(sandbox_switch.clone()).is_some(),
            )
        })
        .unwrap();
    assert!(
        !has_switch,
        "the sandbox's switches are not on Capabilities"
    );
    #[cfg(all(unix, not(lulu_no_sandbox)))]
    {
        assert!(has_button, "io's row points to Security");
        cx.update_window(handle.into(), |_, window, cx| window.click(button, cx))
            .unwrap();
        frame(&mut cx, handle);
        cx.update(|cx| assert_eq!(settings.read(cx).section(), NavSection::Security));
        cx.update_window(handle.into(), |_, window, _| {
            assert!(window.try_find("security").is_some(), "the page is drawn");
        })
        .unwrap();
    }
    #[cfg(any(not(unix), lulu_no_sandbox))]
    assert!(!has_button, "no sandbox, nothing to point to");
}

/// Each slash command that opens a section opens it, through the one
/// dispatcher, on the main window; a palette row of Settings does too.
pub(crate) fn commands_open_their_section(mut cx: HeadlessAppContext) {
    use lulu_app::facts::Facts;
    use lulu_app::views::{settings, Link, SessionView};
    let dir = tempfile::tempdir().unwrap();
    let storage = agent::StorageDirs::at(dir.path());
    let memory = capability_memory::MemoryCapability::in_storage(&storage).session_memory();
    let (backend, saver) = backend(&board_config(), dir.path());
    let (op_tx, _ops) = tokio::sync::mpsc::channel(8);
    let link = Link {
        bridge: backend.bridge,
        op_tx,
        memory,
        saver,
    };
    cx.update(lulu_app::keymap::bind);
    let mut entity = None;
    let handle = cx
        .open_window(size(px(1280.), px(820.)), |window, cx| {
            let workspace = cx.new(|cx| {
                SessionView::new(
                    Some(link),
                    None,
                    Facts::new(board_config(), None),
                    dir.path().to_path_buf(),
                    window,
                    cx,
                )
            });
            entity = Some(workspace.clone());
            let shell = lulu_app::views::Shell::over(workspace, window, cx);
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    let workspace = entity.unwrap();
    let windows = |cx: &mut HeadlessAppContext| cx.update(|cx| cx.windows().len());
    let before = windows(&mut cx);
    for (line, section) in [
        ("/provider", NavSection::Providers),
        ("/capabilities", NavSection::Capabilities),
        ("/security", NavSection::Security),
        ("/sandbox", NavSection::Security),
        ("/mcp", NavSection::Mcp),
        ("/websearch", NavSection::WebSearch),
        ("/logger", NavSection::Logs),
        ("/telemetry", NavSection::Logs),
        ("/settings", NavSection::Logs),
    ] {
        cx.update_window(handle.into(), |_, window, cx| {
            workspace.update(cx, |session_view, cx| {
                session_view.set_composer_text(line, window, cx);
            });
        })
        .unwrap();
        press(&mut cx, handle, "enter");
        cx.update(|cx| {
            let open = settings::current(cx).unwrap_or_else(|| panic!("{line} opens Settings"));
            assert_eq!(open.read(cx).section(), section, "{line}");
        });
        assert_eq!(
            windows(&mut cx),
            before,
            "{line}: a sheet, no window of its own"
        );
        // The sheet has the keyboard; closing it gives the composer the next line.
        press(&mut cx, handle, "cmd-w");
        frame(&mut cx, handle);
        cx.update(|cx| assert!(settings::current(cx).is_none(), "{line}: closed"));
    }
    // A row of the palette's Settings group opens its section as well.
    cx.update_window(handle.into(), |_, window, cx| {
        workspace.update(cx, |session_view, cx| {
            session_view.set_composer_text("", window, cx);
        });
    })
    .unwrap();
    press(&mut cx, handle, "cmd-k");
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("Appearance", cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    press(&mut cx, handle, "enter");
    cx.update(|cx| {
        let open = settings::current(cx).expect("the row opened it");
        assert_eq!(open.read(cx).section(), NavSection::Appearance);
    });
    assert_eq!(windows(&mut cx), before, "no window of its own");
}
