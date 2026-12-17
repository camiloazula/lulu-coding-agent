//! The Providers and Defaults pages: the model selects, a provider that fails, the menus.

use super::*;

/// What a list of a provider says, for a scripted Defaults page.
fn list_of(provider: &str, state: agent::model_ops::ModelListState) -> agent::model_ops::ModelList {
    agent::model_ops::ModelList {
        provider: name(provider),
        state: Arc::new(std::sync::Mutex::new(state)),
        fetch: None,
        words: agent::present::ActionWords::App,
    }
}

/// A list that answered with `models`.
fn loaded(models: &[&str]) -> agent::model_ops::ModelListState {
    agent::model_ops::ModelListState::Loaded(models.iter().map(ToString::to_string).collect())
}

/// A settings window on the Defaults page, over `cfg`, with `lists` as the
/// providers' models. The Defaults section is entered after the lists are in,
/// so no real server is asked.
fn defaults_window(
    cx: &mut HeadlessAppContext,
    cfg: &Config,
    lists: Vec<agent::model_ops::ModelList>,
) -> (
    WindowHandle<Root>,
    Entity<SettingsSheet>,
    Arc<Saver>,
    tempfile::TempDir,
) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (backend, saver) = backend(cfg, dir.path());
    let (handle, settings) = open_settings(cx, backend, Show::default());
    cx.update(|cx| settings.update(cx, |settings, cx| settings.set_model_lists(lists, cx)));
    open_section(cx, handle, NavSection::Defaults);
    (handle, settings, saver, dir)
}

/// The default model is two selects, a Provider and a Model: no list of every
/// model of every provider, and no line that says the default again. They show
/// the default; a model chosen in the Model select is saved at once and the
/// line of status stays silent.
pub(crate) fn the_default_model_is_two_selects(mut cx: HeadlessAppContext) {
    use agent::model_ops::ModelListState::Loading;
    let (handle, settings, saver, _dir) = defaults_window(
        &mut cx,
        &whole_config(),
        vec![
            list_of(
                "Local Ollama",
                loaded(&["qwen3-coder", "llama3.2", "gemma3"]),
            ),
            list_of("openai", loaded(&["gpt-x"])),
            list_of("Groq", Loading),
            list_of("anthropic", Loading),
        ],
    );
    cx.update_window(handle.into(), |_, window, _| {
        for part in ["defaults", "defaults-provider", "defaults-model"] {
            assert!(window.try_find(part).is_some(), "{part} is drawn");
        }
        assert!(window.try_find("defaults-model-value").is_none());
        assert!(
            window.try_find(("default-model", 0usize)).is_none(),
            "no list of models"
        );
        assert_eq!(window.find("defaults-provider").label(), Some("Provider"));
        assert_eq!(window.find("defaults-model").label(), Some("Model"));
    })
    .unwrap();
    assert_eq!(
        shown(&mut cx, &settings),
        (
            Some("Local Ollama".to_string()),
            Some("qwen3-coder".to_string())
        ),
        "the selects show the default"
    );
    for id in ["defaults-provider-select", "defaults-model-select"] {
        assert!(menu_opens(&mut cx, handle, id), "{id} opens");
    }

    // The Model select opens over the page; the arrows and `enter` choose.
    click(&mut cx, handle, "defaults-model-select");
    cx.update_window(handle.into(), |_, window, _| {
        assert_eq!(
            window.find("defaults-model-select").expanded(),
            Some(true),
            "the menu is open"
        );
    })
    .unwrap();
    press(&mut cx, handle, "down");
    press(&mut cx, handle, "enter");
    frame(&mut cx, handle);
    frame(&mut cx, handle);
    assert_eq!(
        saver.config().model,
        Some("Local Ollama:llama3.2".parse().unwrap()),
        "the model chosen is the default"
    );
    assert_eq!(
        shown(&mut cx, &settings).1.as_deref(),
        Some("llama3.2"),
        "the select shows it"
    );
    assert!(
        cx.update(|cx| settings.read(cx).status().is_none()),
        "a choice that shows itself says nothing"
    );
}

/// The Model select is searched: what is typed into its menu narrows the
/// models, and `enter` chooses the first that is left.
pub(crate) fn the_model_select_is_searched(mut cx: HeadlessAppContext) {
    let (handle, settings, saver, _dir) = defaults_window(
        &mut cx,
        &whole_config(),
        vec![list_of(
            "Local Ollama",
            loaded(&["qwen3-coder", "gemma3", "llama3.2", "llama3.3"]),
        )],
    );
    // `esc` shuts the open menu and leaves the sheet; the next one is the sheet's.
    assert!(menu_opens(&mut cx, handle, "defaults-model-select"));
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("defaults").is_some(), "the sheet stayed");
        assert_ne!(window.find("defaults-model-select").expanded(), Some(true));
    })
    .unwrap();
    click(&mut cx, handle, "defaults-model-select");
    cx.update_window(handle.into(), |_, window, cx| window.input("lla", cx))
        .unwrap();
    frame(&mut cx, handle);
    press(&mut cx, handle, "enter");
    frame(&mut cx, handle);
    frame(&mut cx, handle);
    assert_eq!(
        saver.config().model,
        Some("Local Ollama:llama3.2".parse().unwrap()),
        "the search found the model"
    );
    assert_eq!(shown(&mut cx, &settings).1.as_deref(), Some("llama3.2"));
}

/// The Provider select only chooses whose models the Model select lists: it
/// saves nothing, the Model select shows no model of that provider until one
/// is chosen, and coming back to the page starts again from the default's
/// provider.
pub(crate) fn choosing_a_provider_saves_nothing_until_a_model_is_chosen(
    mut cx: HeadlessAppContext,
) {
    let cfg = whole_config();
    let providers = cfg.provider_names();
    let lists = providers
        .iter()
        .map(|provider| {
            list_of(
                provider.as_str(),
                loaded(&[&format!("{provider}-small"), &format!("{provider}-large")]),
            )
        })
        .collect();
    let (handle, settings, saver, _dir) = defaults_window(&mut cx, &cfg, lists);
    let default = cfg.model.clone().unwrap();
    let at = providers
        .iter()
        .position(|provider| *provider == default.provider)
        .unwrap();
    let next = providers[(at + 1) % providers.len()].clone();

    click(&mut cx, handle, "defaults-provider-select");
    press(&mut cx, handle, "down");
    press(&mut cx, handle, "enter");
    frame(&mut cx, handle);
    frame(&mut cx, handle);
    assert_eq!(
        shown(&mut cx, &settings),
        (Some(next.to_string()), None),
        "the browsed provider shows no chosen model"
    );
    assert_eq!(saver.config().model, cfg.model, "nothing was saved");
    assert!(cx.update(|cx| settings.read(cx).status().is_none()));

    // A model of that provider is the default once it is chosen.
    click(&mut cx, handle, "defaults-model-select");
    press(&mut cx, handle, "down");
    press(&mut cx, handle, "enter");
    frame(&mut cx, handle);
    frame(&mut cx, handle);
    let saved = saver.config().model.expect("a default");
    assert_eq!(saved.provider, next, "the default moved to that provider");
    assert_eq!(
        shown(&mut cx, &settings),
        (Some(next.to_string()), Some(saved.id.clone()))
    );

    // Browse away again, leave the page and come back: it starts from the
    // default's provider, with its model.
    click(&mut cx, handle, "defaults-provider-select");
    press(&mut cx, handle, "down");
    press(&mut cx, handle, "enter");
    frame(&mut cx, handle);
    assert_ne!(shown(&mut cx, &settings).0, Some(next.to_string()));
    open_section(&mut cx, handle, NavSection::Permissions);
    open_section(&mut cx, handle, NavSection::Defaults);
    assert_eq!(
        shown(&mut cx, &settings),
        (Some(next.to_string()), Some(saved.id)),
        "back on the default"
    );
}

/// The raw words of the Local Ollama provider's failure.
const RAW_OLLAMA: &str = "error sending request for url (http://127.0.0.1:11434/v1/models)";
/// The raw words of the Groq provider's failure.
const RAW_GROQ: &str = "401 Unauthorized: invalid api key";

/// A provider that fails shows its trouble as a short pill, with the raw words
/// behind it only when they are asked for, as an MCP server does; one with
/// nothing behind its words is a pill that does not open. A default whose
/// provider is down still shows its model.
pub(crate) fn a_provider_that_fails_shows_a_pill_and_its_details_when_asked(
    mut cx: HeadlessAppContext,
) {
    use agent::model_ops::ModelListState::{Error, Loading};
    use agent::provider_ops::ProviderProblem;
    // A fifth provider, still loading.
    let mut cfg = whole_config();
    cfg.add_provider(
        name("lab"),
        ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some("http://127.0.0.1:9/v1".to_string()),
            ..Default::default()
        },
    );
    let (handle, settings, saver, _dir) = defaults_window(
        &mut cx,
        &cfg,
        vec![
            list_of(
                "Local Ollama",
                Error(ProviderProblem {
                    summary: "Not reachable at 127.0.0.1:11434".to_string(),
                    detail: Some(RAW_OLLAMA.to_string()),
                }),
            ),
            list_of(
                "Groq",
                Error(ProviderProblem {
                    summary: "The key was refused (401)".to_string(),
                    detail: Some(RAW_GROQ.to_string()),
                }),
            ),
            list_of("anthropic", Error(ProviderProblem::plain("No API key"))),
            list_of("openai", loaded(&[])),
            list_of("lab", Loading),
        ],
    );
    let names = cfg.provider_names();
    a_down_default_shows_its_model_and_a_pill(&mut cx, handle, &settings);
    browsing_shuts_the_details(&mut cx, handle, &settings, &names);
    assert_eq!(saver.config().model, whole_config().model, "nothing saved");
    fix_lands_on_the_providers_form(&mut cx, handle, &settings);
    some_pills_do_not_open_and_some_providers_have_none(&mut cx, handle, &settings, &names);
}

/// The default's provider is down: its model is still the select's, and its
/// pill opens on the raw words.
fn a_down_default_shows_its_model_and_a_pill(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    settings: &Entity<SettingsSheet>,
) {
    use agent::present::{HIDE_ERROR_LABEL, SHOW_ERROR_LABEL};
    assert_eq!(
        shown(cx, settings),
        (
            Some("Local Ollama".to_string()),
            Some("qwen3-coder".to_string())
        )
    );
    assert!(
        !menu_opens(cx, handle, "defaults-model-select"),
        "a provider that does not answer lists nothing to choose"
    );
    cx.update_window(handle.into(), |_, window, _| {
        let pill = window.find("defaults-problem");
        assert_eq!(pill.label(), Some(SHOW_ERROR_LABEL));
        assert!(
            window.try_find("defaults-problem-details").is_none(),
            "the raw words wait to be asked for"
        );
        assert!(window.try_find("default-fix").is_some());
    })
    .unwrap();
    click(cx, handle, "defaults-problem");
    cx.update_window(handle.into(), |_, window, _| {
        assert_eq!(
            window.find("defaults-problem").label(),
            Some(HIDE_ERROR_LABEL)
        );
        assert_eq!(
            window.find("defaults-problem-details").label(),
            Some(RAW_OLLAMA),
            "the details are the raw words"
        );
    })
    .unwrap();
}

/// Browse `provider`, one of `names`, in the Defaults page's provider
/// select, from the one shown now.
fn browse(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    settings: &Entity<SettingsSheet>,
    names: &[ProviderName],
    provider: &str,
) {
    let at = names
        .iter()
        .position(|name| name.as_str() == provider)
        .unwrap();
    let from = cx
        .update(|cx| settings.read(cx).default_provider_shown(cx))
        .unwrap();
    let from = names.iter().position(|name| name.as_str() == from).unwrap();
    click(cx, handle, "defaults-provider-select");
    let (key, times) = if at >= from {
        ("down", at - from)
    } else {
        ("up", from - at)
    };
    for _ in 0..times {
        press(cx, handle, key);
    }
    press(cx, handle, "enter");
    frame(cx, handle);
    frame(cx, handle);
    assert_eq!(
        cx.update(|cx| settings.read(cx).default_provider_shown(cx))
            .as_deref(),
        Some(provider)
    );
}

/// Browsing another provider that fails, with the details open, shuts them:
/// they were the first one's, and the new pill says what it opens.
fn browsing_shuts_the_details(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    settings: &Entity<SettingsSheet>,
    names: &[ProviderName],
) {
    use agent::present::SHOW_ERROR_LABEL;
    browse(cx, handle, settings, names, "Groq");
    cx.update_window(handle.into(), |_, window, _| {
        assert_eq!(
            window.find("defaults-problem").label(),
            Some(SHOW_ERROR_LABEL),
            "the other provider's pill is shut"
        );
        assert!(window.try_find("defaults-problem-details").is_none());
    })
    .unwrap();
    click(cx, handle, "defaults-problem");
    cx.update_window(handle.into(), |_, window, _| {
        assert_eq!(
            window.find("defaults-problem-details").label(),
            Some(RAW_GROQ)
        );
    })
    .unwrap();
    click(cx, handle, "defaults-problem");
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("defaults-problem-details").is_none());
    })
    .unwrap();
}

/// Fix in Providers lands on the form of the provider browsed, then on the
/// default's.
fn fix_lands_on_the_providers_form(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    settings: &Entity<SettingsSheet>,
) {
    // Fix in Providers on a provider that is browsed, not the default, lands on
    // that provider's form.
    click(cx, handle, "default-fix");
    frame(cx, handle);
    assert_eq!(
        cx.update(|cx| settings.read(cx).section()),
        NavSection::Providers
    );
    assert_eq!(value_of(cx, settings, "p.name"), "Groq");
    open_section(cx, handle, NavSection::Defaults);

    // Fix in Providers lands on that provider's form.
    click(cx, handle, "default-fix");
    frame(cx, handle);
    assert_eq!(
        cx.update(|cx| settings.read(cx).section()),
        NavSection::Providers
    );
    assert_eq!(value_of(cx, settings, "p.name"), "Local Ollama");
    open_section(cx, handle, NavSection::Defaults);
}

/// Browsing a provider with nothing more to say than its words: a pill that
/// does not open. One that lists no model, or is loading, has no pill.
fn some_pills_do_not_open_and_some_providers_have_none(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    settings: &Entity<SettingsSheet>,
    names: &[ProviderName],
) {
    browse(cx, handle, settings, names, "anthropic");
    cx.update_window(handle.into(), |_, window, _| {
        let pill = window.find("defaults-problem");
        assert_eq!(pill.label(), Some("No API key"), "nothing to open");
    })
    .unwrap();
    click(cx, handle, "defaults-problem");
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("defaults-problem-details").is_none());
    })
    .unwrap();
    assert!(!menu_opens(cx, handle, "defaults-model-select"));
    browse(cx, handle, settings, names, "openai");
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("defaults-problem").is_none(), "no pill");
        assert!(window.try_find("default-fix").is_some(), "but a way to fix");
    })
    .unwrap();
    assert!(!menu_opens(cx, handle, "defaults-model-select"));
    browse(cx, handle, settings, names, "lab");
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("defaults-problem").is_none());
        assert!(window.try_find("default-fix").is_none(), "still loading");
    })
    .unwrap();
    assert!(!menu_opens(cx, handle, "defaults-model-select"));
}

/// A connection test that fails is a pill under the buttons, with the raw
/// words behind it only when they are asked for; choosing another provider
/// closes them.
pub(crate) fn a_failed_connection_test_is_a_pill_with_details(mut cx: HeadlessAppContext) {
    use agent::present::{HIDE_ERROR_LABEL, SHOW_ERROR_LABEL};
    use agent::provider_ops::ProviderProblem;
    const RAW: &str = "error sending request for url (https://api.groq.com/openai/v1/models)";
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (backend, _) = backend(&board_config(), dir.path());
    let (handle, settings) = open_settings(&mut cx, backend, Show::provider(name("Groq")));
    cx.update(|cx| {
        settings.update(cx, |settings, cx| {
            settings.set_test(
                Test::standing_at(Some(TestVerdict {
                    words: format!("could not connect: {RAW}"),
                    reachable: false,
                    problem: Some(ProviderProblem {
                        summary: "Not reachable at api.groq.com".to_string(),
                        detail: Some(RAW.to_string()),
                    }),
                })),
                cx,
            );
        });
    });
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        assert!(
            window.try_find("provider-test-answer").is_none(),
            "the failure is not a line of red beside the button"
        );
        assert_eq!(
            window.find("provider-test-problem").label(),
            Some(SHOW_ERROR_LABEL)
        );
        assert!(window.try_find("provider-test-details").is_none());
    })
    .unwrap();
    click(&mut cx, handle, "provider-test-problem");
    cx.update_window(handle.into(), |_, window, _| {
        assert_eq!(
            window.find("provider-test-problem").label(),
            Some(HIDE_ERROR_LABEL)
        );
        assert_eq!(window.find("provider-test-details").label(), Some(RAW));
    })
    .unwrap();

    // Another provider's form starts with the details closed, whatever its
    // test says.
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("provider", 1usize), cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    cx.update(|cx| {
        settings.update(cx, |settings, cx| {
            settings.set_test(
                Test::standing_at(Some(TestVerdict {
                    words: "could not connect".to_string(),
                    reachable: false,
                    problem: Some(ProviderProblem {
                        summary: "Not reachable at 127.0.0.1:8080".to_string(),
                        detail: Some("refused".to_string()),
                    }),
                })),
                cx,
            );
        });
    });
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        assert!(
            window.try_find("provider-test-details").is_none(),
            "choosing another provider closed the details"
        );
        assert!(window.try_find("provider-test-problem").is_some());
    })
    .unwrap();
}

/// The Defaults board: the Provider and Model selects, with the default's
/// provider down: its pill, the raw words behind it asked for, and the way to
/// Providers; the default's model still in the Model select, dimmed.
pub(crate) fn defaults(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    use agent::model_ops::ModelListState::Error;
    use agent::provider_ops::ProviderProblem;
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, _settings, _saver, _dir) = defaults_window(
        &mut cx,
        &whole_config(),
        vec![
            list_of(
                "Local Ollama",
                Error(ProviderProblem {
                    summary: "Not reachable at 127.0.0.1:11434".to_string(),
                    detail: Some(
                        "error sending request for url (http://127.0.0.1:11434/v1/models)"
                            .to_string(),
                    ),
                }),
            ),
            list_of("openai", loaded(&["gpt-5.5", "gpt-5.5-mini"])),
            list_of("Groq", Error(ProviderProblem::plain("No API key"))),
            list_of("anthropic", loaded(&["claude-sonnet-5-5"])),
        ],
    );
    click(&mut cx, handle, "defaults-problem");
    cx.update_window(handle.into(), |_, window, _| {
        for part in [
            "defaults",
            "defaults-provider-select",
            "defaults-model-select",
            "defaults-problem",
            "defaults-problem-details",
            "default-fix",
        ] {
            assert!(window.try_find(part).is_some(), "{part} is drawn");
        }
    })
    .unwrap();
    save(
        &mut cx,
        handle,
        out,
        &crate::golden::named("app-settings-defaults-problem", dark),
    );
}

/// Whether pressing the select `id` opens its menu (a disabled select does
/// not); an open menu is shut again with `esc`.
fn menu_opens(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, id: &'static str) -> bool {
    click(cx, handle, id);
    let open = cx
        .update_window(handle.into(), |_, window, _| {
            window.find(id).expanded() == Some(true)
        })
        .unwrap();
    if open {
        press(cx, handle, "escape");
        frame(cx, handle);
    }
    open
}

/// A provider's list settles while the Provider menu is open (a slow server
/// that fails after the page was drawn): the menu keeps its cursor, and `enter`
/// browses the provider the cursor was on.
pub(crate) fn a_list_that_settles_under_the_open_provider_menu_leaves_its_cursor(
    mut cx: HeadlessAppContext,
) {
    use agent::model_ops::ModelListState;
    use agent::provider_ops::ProviderProblem;
    let cfg = whole_config();
    let providers = cfg.provider_names();
    let lists: Vec<_> = providers
        .iter()
        .map(|provider| list_of(provider.as_str(), loaded(&["a", "b"])))
        .collect();
    let at = providers
        .iter()
        .position(|provider| Some(provider) == cfg.model.as_ref().map(|model| &model.provider))
        .unwrap();
    // The list two places on, which will fail under the menu; the cursor is
    // one place on.
    let (target, settling) = (
        providers[(at + 1) % providers.len()].clone(),
        Arc::clone(&lists[(at + 2) % providers.len()].state),
    );
    let (handle, settings, _saver, _dir) = defaults_window(&mut cx, &cfg, lists);
    click(&mut cx, handle, "defaults-provider-select");
    press(&mut cx, handle, "down");
    *settling.lock().unwrap() = ModelListState::Error(ProviderProblem::plain("Not reachable"));
    cx.update(|cx| settings.update(cx, |_, cx| cx.notify()));
    frame(&mut cx, handle);
    frame(&mut cx, handle);
    press(&mut cx, handle, "enter");
    frame(&mut cx, handle);
    frame(&mut cx, handle);
    assert_eq!(
        shown(&mut cx, &settings).0,
        Some(target.to_string()),
        "the cursor stayed where it was"
    );
}

/// `esc` in the open Font menu (searchable, like the Model's) shuts the menu and
/// leaves the sheet; the next `esc` closes the sheet.
pub(crate) fn esc_in_the_font_menu_shuts_the_menu_and_not_the_sheet(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (backend, _) = backend(&board_config(), dir.path());
    let (handle, _settings) =
        open_settings(&mut cx, backend, Show::section(NavSection::Appearance));
    frame(&mut cx, handle);
    click(&mut cx, handle, "appearance-font-select");
    cx.update_window(handle.into(), |_, window, _| {
        assert_eq!(
            window.find("appearance-font-select").expanded(),
            Some(true),
            "the menu is open"
        );
    })
    .unwrap();
    press(&mut cx, handle, "escape");
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("settings").is_some(), "the sheet stayed");
        assert_ne!(
            window.find("appearance-font-select").expanded(),
            Some(true),
            "the menu shut"
        );
    })
    .unwrap();
    press(&mut cx, handle, "escape");
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        assert!(
            window.try_find("settings").is_none(),
            "the next one is the sheet's"
        );
    })
    .unwrap();
}
