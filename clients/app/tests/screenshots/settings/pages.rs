//! The pages: keys seen and saved, a section each, the editor, log level, switches, effort.

use super::*;

/// The row under the Notifications switch follows what macOS says, offers the
/// button for it, and says nothing of macOS while Lulu's switch is off.
pub(crate) fn the_macos_row_follows_what_macos_says(mut cx: HeadlessAppContext) {
    use lulu_app::authorization::{settle, Authorization};
    let dir = tempfile::tempdir().unwrap();
    let (backend, saver) = backend(&board_config(), dir.path());
    let (handle, _settings) = open_settings(&mut cx, backend, Show::section(NavSection::Editor));
    let pressable = |cx: &mut HeadlessAppContext| {
        frame(cx, handle);
        cx.update_window(handle.into(), |_, window, _| {
            (
                window.try_find("editor-macos-ask").is_some(),
                window.try_find("editor-macos-open").is_some(),
            )
        })
        .unwrap()
    };
    for (state, ask, open) in [
        (Authorization::Unknown, true, false),
        (Authorization::Errored, true, true),
        (Authorization::TurnedOff, false, true),
        (Authorization::Allowed, false, false),
        (Authorization::NoBundle, false, false),
    ] {
        cx.update(|cx| settle(state, cx));
        assert_eq!(pressable(&mut cx), (ask, open), "{state:?}");
    }
    // Lulu's own switch off: nothing of macOS is offered, whatever it says.
    saver.change(|cfg| cfg.app.notifications = Some(false));
    for state in [
        Authorization::Unknown,
        Authorization::Errored,
        Authorization::TurnedOff,
    ] {
        cx.update(|cx| settle(state, cx));
        assert_eq!(pressable(&mut cx), (false, false), "{state:?}, switch off");
    }
}

/// A key saved in the window goes to the OS keyring on a thread of its own,
/// bound to the address, never to the file; it is the key the next start (the
/// terminal UI's) finds.
pub(crate) fn a_key_saved_in_the_window_is_the_key_the_tui_finds(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let groq = name("Groq");
    let address = "https://api.groq.com/openai/v1";
    let mut cfg = Config::default();
    cfg.add_provider(
        groq.clone(),
        ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some(address.to_string()),
            ..Default::default()
        },
    );
    let store = Arc::new(MemoryStore::new());
    let (backend, saver) = backend_keeping(&cfg, dir.path(), store.clone());
    let (handle, settings) = open_settings(&mut cx, backend, Show::provider(groq.clone()));
    type_into(&mut cx, handle, &settings, "p.key", "sk-groq-typed");
    wait_until(&mut cx, "the key to be written", |cx| {
        cx.update(|cx| !settings.read(cx).saving_key())
            && agent::credentials::read_provider_key(store.as_ref(), &groq)
                .is_ok_and(|entry| entry.is_some())
    });
    // The entry holds the key with the address it was entered for.
    let entry = agent::credentials::read_provider_key(store.as_ref(), &groq)
        .unwrap()
        .expect("an entry")
        .expect("in the format lulu writes");
    assert_eq!(
        agent::credentials::ExposeSecret::expose_secret(entry.key()),
        "sk-groq-typed"
    );
    assert!(agent::credentials::same_key_address(
        entry.address(),
        &agent::credentials::key_address(&saver.config(), &groq).unwrap()
    ));
    // The file records only that a key is in the keyring.
    wait_until(&mut cx, "the config to be written", |_| {
        saver.flush().is_ok()
            && std::fs::read_to_string(dir.path().join("config.yaml"))
                .is_ok_and(|file| file.contains("has_keyring_secret"))
    });
    let file = std::fs::read_to_string(dir.path().join("config.yaml")).unwrap();
    assert!(!file.contains("sk-groq-typed"), "{file}");
    // A fresh start fetches it from the keyring, as the terminal UI does.
    let mut global = saver.global();
    global.held_keys.resolved_keys.clear();
    let mut merged = global.clone();
    let outcome = agent::credentials::hydrate_pair(&mut merged, &mut global, store.as_ref());
    assert!(outcome.is_complete(), "{outcome:?}");
    assert_eq!(
        merged
            .api_key(&groq)
            .map(|key| agent::credentials::ExposeSecret::expose_secret(&key).to_string()),
        Some("sk-groq-typed".to_string()),
        "the key the TUI finds"
    );
    // The form says so in the key field, and the field is empty again.
    frame(&mut cx, handle);
    cx.update(|cx| {
        assert!(!settings.read(cx).saving_key());
        let input = settings.read(cx).input_of("p.key").unwrap();
        assert_eq!(
            input.read(cx).value().to_string(),
            "",
            "a key is never shown"
        );
    });
}

/// A secret's box has an eye at its end: a press shows what was typed in
/// clear and another masks it again, the keyboard stays in the box and
/// nothing is saved by it. Leaving the box saves the key as before and masks
/// the box again, so the next edit starts masked.
pub(crate) fn a_secrets_eye_shows_what_was_typed_until_the_box_is_left(mut cx: HeadlessAppContext) {
    use gpui_kit::Focusable as _;
    let dir = tempfile::tempdir().unwrap();
    let groq = name("Groq");
    let mut cfg = Config::default();
    cfg.add_provider(
        groq.clone(),
        ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some("https://api.groq.com/openai/v1".to_string()),
            ..Default::default()
        },
    );
    let store = Arc::new(MemoryStore::new());
    let (backend, _saver) = backend_keeping(&cfg, dir.path(), store.clone());
    let (handle, settings) = open_settings(&mut cx, backend, Show::provider(groq.clone()));
    frame(&mut cx, handle);
    let input = cx
        .update(|cx| settings.read(cx).input_of("p.key"))
        .expect("the key box is drawn");
    let masked =
        |cx: &mut HeadlessAppContext| cx.update(|cx| input.read(cx).presentation().is_masked());
    let eye = |cx: &mut HeadlessAppContext| {
        frame(cx, handle);
        crate::sidebar::label_of(cx, handle, "API key-reveal")
    };
    let press_eye = |cx: &mut HeadlessAppContext| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.click("API key-reveal", cx);
        })
        .unwrap();
        frame(cx, handle);
    };
    assert!(masked(&mut cx), "a key is masked as it is typed");
    assert_eq!(eye(&mut cx), "Show what was typed");

    cx.update_window(handle.into(), |_, window, cx| {
        input.update(cx, |state, cx| state.focus(window, cx));
        window.input("sk-peek", cx);
    })
    .unwrap();
    press_eye(&mut cx);
    assert!(!masked(&mut cx), "the eye shows what was typed");
    assert_eq!(eye(&mut cx), "Hide what was typed");
    assert_eq!(value_of(&mut cx, &settings, "p.key"), "sk-peek");
    let focused = cx
        .update_window(handle.into(), |_, window, cx| {
            input.focus_handle(cx).is_focused(window)
        })
        .unwrap();
    assert!(focused, "the keyboard stays in the box");
    cx.settle();
    assert!(
        agent::credentials::read_provider_key(store.as_ref(), &groq).is_ok_and(|key| key.is_none())
            && cx.update(|cx| !settings.read(cx).saving_key()),
        "a press on the eye saves nothing"
    );
    press_eye(&mut cx);
    assert!(masked(&mut cx), "a second press masks it again");
    press_eye(&mut cx);
    assert!(!masked(&mut cx));

    // Leaving the box saves the key and masks the box again.
    press(&mut cx, handle, "enter");
    wait_until(&mut cx, "the key to be written", |cx| {
        cx.update(|cx| !settings.read(cx).saving_key())
            && agent::credentials::read_provider_key(store.as_ref(), &groq)
                .is_ok_and(|entry| entry.is_some())
    });
    frame(&mut cx, handle);
    assert!(masked(&mut cx), "the next edit starts masked");
    assert_eq!(eye(&mut cx), "Show what was typed");
    assert_eq!(
        value_of(&mut cx, &settings, "p.key"),
        "",
        "a key is never shown"
    );
}

/// A project config that moves a provider's address leaves its key unused,
/// and the window says it in the words the terminal UI's list and form use.
pub(crate) fn a_project_that_moves_the_address_shows_the_same_words(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let groq = name("Groq");
    let mut cfg = Config::default();
    let mut section = ProviderConfig {
        protocol: Some(BackendProtocol::OpenAi),
        base_url: Some("https://project.example/v1".to_string()),
        has_keyring_secret: true,
        ..Default::default()
    };
    section.key_withheld = Some(agent::config::schema::WithheldKey {
        file: std::path::PathBuf::from("/work/repo/.lulu/config.yaml"),
        changed: vec!["base_url"],
        had_key: true,
    });
    cfg.add_provider(groq.clone(), section);
    cfg.set_resolved_key(&groq, Some(SecretString::from("sk-withheld")));
    let words = agent::present::provider_key_words(&cfg, &groq);
    assert_eq!(words, "key not used (project config)");
    let (backend, _) = backend(&cfg, dir.path());
    let (handle, settings) = open_settings(&mut cx, backend, Show::provider(groq));
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        let row = window.find(("provider", 0usize));
        assert_eq!(
            row.value().map(ToString::to_string).as_deref(),
            Some(words.as_str())
        );
        assert!(window.try_find("provider-key").is_some());
    })
    .unwrap();
    // The key field's note is the TUI's detail line: nothing is sent here.
    let note = cx
        .update_window(handle.into(), |_, window, _| {
            window
                .find((gpui_kit::ElementId::from("provider-key"), "note"))
                .label()
                .map(ToString::to_string)
        })
        .unwrap()
        .expect("the note says why");
    assert!(note.starts_with("Not used in this project: "), "{note}");
    assert!(note.contains("changes the base_url"), "{note}");
    let _ = settings;
}

/// Every section is a page of its own, reached from the list on the left; the
/// window keeps the one last shown.
pub(crate) fn every_section_has_its_page(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (backend, _) = backend(&board_config(), dir.path());
    let (handle, settings) = open_settings(&mut cx, backend, Show::default());
    let pages = [
        (NavSection::Providers, "providers"),
        (NavSection::Defaults, "defaults"),
        (NavSection::Effort, "effort"),
        (NavSection::Permissions, "permissions"),
        (NavSection::Security, "security"),
        (NavSection::Profiles, "profiles"),
        (NavSection::Capabilities, "capabilities"),
        (NavSection::Mcp, "mcp"),
        (NavSection::WebSearch, "web-search"),
        (NavSection::Editor, "editor"),
        (NavSection::Appearance, "appearance"),
        (NavSection::Logs, "logs"),
    ];
    for (section, page) in pages {
        frame(&mut cx, handle);
        cx.update_window(handle.into(), |_, window, cx| {
            window.click(("settings-section", section as usize), cx);
        })
        .unwrap();
        frame(&mut cx, handle);
        cx.update_window(handle.into(), |_, window, _| {
            assert!(window.try_find(page).is_some(), "{page} is drawn");
        })
        .unwrap();
        cx.update(|cx| assert_eq!(settings.read(cx).section(), section));
    }
}

/// Delete asks, saying what it does not undo, before anything is removed.
pub(crate) fn delete_asks_first(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (backend, saver) = backend(&board_config(), dir.path());
    let (handle, _settings) = open_settings(&mut cx, backend, Show::provider(name("openai")));
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("provider-delete", cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("provider-delete-ask").is_some(), "it asks");
    })
    .unwrap();
    assert!(
        saver.config().providers.contains_key(&name("openai")),
        "nothing is removed yet"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("provider-delete-keep", cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("provider-delete-ask").is_none(), "kept");
    })
    .unwrap();
    assert!(saver.config().providers.contains_key(&name("openai")));
}

/// The editor and the switches are saved under `app.*`, and the editor
/// applies at once.
pub(crate) fn the_editor_is_saved(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (backend, saver) = backend(&board_config(), dir.path());
    let (handle, settings) = open_settings(&mut cx, backend, Show::section(NavSection::Editor));
    type_into(&mut cx, handle, &settings, "a.editor", "Zed");
    frame(&mut cx, handle);
    assert_eq!(saver.config().app.editor(), Some("Zed"));
    cx.update(|cx| {
        assert_eq!(
            lulu_app::settings::Editor::current(cx).as_deref(),
            Some("Zed")
        );
    });
    // A name that would be read as an option is refused and nothing is saved.
    type_into(&mut cx, handle, &settings, "a.editor", "-a");
    frame(&mut cx, handle);
    assert_eq!(saver.config().app.editor(), Some("Zed"));
    cx.update(|cx| {
        let (tone, _) = settings.read(cx).status().cloned().expect("it says why");
        assert_eq!(tone, settings::kit::Tone::Err);
    });
    saver.change(|cfg| cfg.app.editor = None);
}

/// The log level is a select on the Level row: it opens a menu over the page
/// (nothing under it moves), the keyboard walks it, `enter` saves the level,
/// and `esc` shuts the menu without closing the sheet.
pub(crate) fn the_log_level_is_a_select(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (backend, saver) = backend(&board_config(), dir.path());
    let (handle, _) = open_settings(&mut cx, backend, Show::section(NavSection::Logs));
    frame(&mut cx, handle);
    assert_eq!(saver.config().logger.level(), "info");
    let below = |cx: &mut HeadlessAppContext| {
        cx.update_window(handle.into(), |_, window, _| {
            window.find("logs-folder").bounds().origin
        })
        .unwrap()
    };
    let before = below(&mut cx);
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("log-level-select", cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    assert_eq!(below(&mut cx), before, "the menu floats over the page");
    press(&mut cx, handle, "escape");
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        assert!(
            window.try_find("logs").is_some(),
            "esc shut the menu, not the sheet"
        );
    })
    .unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("log-level-select", cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    press(&mut cx, handle, "down");
    press(&mut cx, handle, "enter");
    frame(&mut cx, handle);
    frame(&mut cx, handle);
    assert_eq!(saver.config().logger.level(), "debug");
}

/// The Logs page with the Level select open.
pub(crate) fn log_level_menu(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let dir = tempfile::tempdir().unwrap();
    let (backend, _) = backend(&board_config(), dir.path());
    let (handle, _) = open_settings(&mut cx, backend, Show::section(NavSection::Logs));
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("log-level-select", cx);
    })
    .unwrap();
    // The menu fades in: draw it whole.
    frame(&mut cx, handle);
    std::thread::sleep(std::time::Duration::from_millis(400));
    let theme = if dark { "dark" } else { "light" };
    save(
        &mut cx,
        handle,
        out,
        &format!("app-settings-log-level-{theme}"),
    );
}

/// A switch row (`app.md` §9.12): the switch is the last thing in its row, at
/// its right edge and centred, so it has no `on`/`off` word after it; it names
/// the row to a screen reader, shows its state as `checked`, and a click flips
/// and saves it. A text field is the page's width less 24 px, its box under
/// its label.
pub(crate) fn a_switch_row_has_no_word_and_names_itself(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (backend, saver) = backend(&board_config(), dir.path());
    let (handle, _settings) = open_settings(&mut cx, backend, Show::section(NavSection::Editor));
    frame(&mut cx, handle);
    let rows = [
        (
            "editor-notifications",
            "editor-notifications-switch",
            "Notifications",
        ),
        ("editor-sound", "editor-sound-switch", "Sound"),
    ];
    cx.update_window(handle.into(), |_, window, _| {
        for (row, switch, name) in rows {
            let (row, switch) = (window.find(row), window.find(switch));
            assert_eq!(row.label(), Some(name), "{name}: the row is named");
            assert_eq!(switch.label(), Some(name), "{name}: so is the switch");
            let (row, switch) = (row.bounds(), switch.bounds());
            assert_eq!(
                switch.right(),
                row.right(),
                "{name}: nothing, no on/off word, after the switch"
            );
            assert!(
                (switch.center().y - row.center().y).abs() < px(1.),
                "{name}: the switch is centred in its row"
            );
        }
        let field = window.find("editor-editor").bounds();
        let note = window
            .find((gpui_kit::ElementId::from("editor-editor"), "note"))
            .bounds();
        assert_eq!(note.left(), field.left(), "the note is under the label");
        // The page's content ends inside its 28 px padding (`kit::page`).
        let content = window.find("editor").bounds().right() - px(28.);
        assert_eq!(field.right(), content, "the field spans the page");
        assert_eq!(
            note.right() + px(24.),
            content,
            "the field is the page's width less 24 px"
        );
        assert!(
            note.top() > field.top() + px(40.),
            "label and box come before the note, one over the other"
        );
    })
    .unwrap();
    let checked = |cx: &mut HeadlessAppContext, id: &'static str| {
        frame(cx, handle);
        cx.update_window(handle.into(), |_, window, _| window.find(id).checked())
            .unwrap()
    };
    assert_eq!(checked(&mut cx, "editor-sound-switch"), Some(false));
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("editor-sound-switch", cx);
    })
    .unwrap();
    assert!(saver.config().app.sound());
    assert_eq!(checked(&mut cx, "editor-sound-switch"), Some(true));
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("settings-section", NavSection::Logs as usize), cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        let (row, switch) = (
            window.find("logs-logging"),
            window.find("logs-logging-switch"),
        );
        assert_eq!(row.label(), Some("Logging"), "the Logs switch row is named");
        assert_eq!(switch.bounds().right(), row.bounds().right());
    })
    .unwrap();
}

/// Effort and thinking is two rows (`app.md` §9.12, "The Settings sheet"),
/// each its name and what it does on the left and its control on the right:
/// Thinking a switch, Effort a single select of the levels. The switch shows
/// the saved state and a click flips and saves it; a level picked in the
/// select is saved. The page names no provider or model. Where the engine
/// offers neither, both rows say `locked` and draw no control.
pub(crate) fn effort_and_thinking_are_two_rows(mut cx: HeadlessAppContext, out: &Path) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = board_config();
    cfg.add_provider(
        name("llama"),
        ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some("http://127.0.0.1:9931/v1".to_string()),
            engine: Some(EngineChoice::Named(Engine::LlamaCpp)),
            effort_levels: Some(vec!["low".to_string(), "high".to_string()]),
            ..Default::default()
        },
    );
    cfg.model = Some("llama:qwen3".parse().unwrap());
    cfg.set_effort(&name("llama"), "high");
    let (with_both, saver) = backend(&cfg, dir.path());
    let (handle, _settings) = open_settings(&mut cx, with_both, Show::section(NavSection::Effort));
    let checked = |cx: &mut HeadlessAppContext| {
        frame(cx, handle);
        cx.update_window(handle.into(), |_, window, _| {
            window.find("effort-thinking-switch").checked()
        })
        .unwrap()
    };
    assert_eq!(checked(&mut cx), Some(true), "thinking is on by default");
    save(&mut cx, handle, out, "app-settings-effort-controls-dark");
    cx.update_window(handle.into(), |_, window, _| {
        for (row, control, name) in [
            ("effort-thinking", "effort-thinking-switch", "Thinking"),
            ("effort-effort", "effort-effort-select", "Effort"),
        ] {
            let (row, control) = (window.find(row), window.find(control));
            assert_eq!(row.label(), Some(name), "{name}: the row is named");
            assert_eq!(
                control.bounds().right(),
                row.bounds().right(),
                "{name}: the control is at the row's right, nothing after it"
            );
            assert!(
                (control.bounds().center().y - row.bounds().center().y).abs() < px(1.),
                "{name}: the control is centred in its row"
            );
        }
        assert!(
            window.try_find("effort-for").is_none() && window.try_find("effort-note").is_none(),
            "the page names no provider or model"
        );
    })
    .unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("effort-thinking-switch", cx);
    })
    .unwrap();
    assert_eq!(checked(&mut cx), Some(false));
    assert_eq!(saver.config().thinking(&name("llama")), "off", "saved");
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("effort-thinking-switch", cx);
    })
    .unwrap();
    assert_eq!(checked(&mut cx), Some(true));
    assert_eq!(saver.config().thinking(&name("llama")), "on", "saved again");

    // The select opens its menu of the levels (a press on its trigger, the
    // select's `input`), and the one picked is saved.
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("input", cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        assert_eq!(
            window.find("effort-effort-select").expanded(),
            Some(true),
            "the menu is open"
        );
    })
    .unwrap();
    // The menu has the keyboard on the saved level, `high`: `up` is `low`.
    press(&mut cx, handle, "up");
    press(&mut cx, handle, "enter");
    frame(&mut cx, handle);
    frame(&mut cx, handle);
    assert_eq!(
        saver.config().effort(&name("llama")),
        "low",
        "the level picked is saved"
    );

    // An engine with no switch and a model with no levels: both locked.
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = board_config();
    cfg.model = Some("Local Ollama:qwen3-coder".parse().unwrap());
    let (neither, _) = backend(&cfg, dir.path());
    let (handle, _settings) = open_settings(&mut cx, neither, Show::section(NavSection::Effort));
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        assert_eq!(window.find("effort-thinking").label(), Some("Thinking"));
        assert_eq!(window.find("effort-effort").label(), Some("Effort"));
        assert!(
            window.try_find("effort-thinking-switch").is_none()
                && window.try_find("effort-effort-select").is_none(),
            "a locked row draws no control"
        );
    })
    .unwrap();
}
