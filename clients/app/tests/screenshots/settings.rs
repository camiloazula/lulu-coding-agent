//! The Settings sheet board (`app.md` §11), headless: Providers, with Groq's
//! form open, a key that is not used and Test connection answered, drawn on
//! the main window. Renders to `target/screenshots/` and asserts what the
//! board shows is there.

#![expect(
    clippy::panic,
    reason = "a test that waited in vain says what it waited for"
)]
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use crate::Settle as _;
use std::path::Path;
use std::sync::Arc;

use agent::config::schema::ProviderConfig;
use agent::config_writer::ConfigWriter;
use agent::credentials::{KeyRefusal, MemoryStore, SecretString};
use agent::model::{Engine, EngineChoice};
use agent::provider_ops::connection_test::{Outcome, Test};
use agent::{BackendProtocol, Config, ProviderName};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::bridge::Bridge;
use lulu_app::sections::Section;
use lulu_app::settings::Saver;
use lulu_app::views::settings::{self, Backend, SettingsSheet, Show};

#[path = "settings/esc_and_search.rs"]
mod esc_and_search;
#[path = "settings/pages.rs"]
mod pages;
#[path = "settings/saving.rs"]
mod saving;
#[path = "settings/security.rs"]
mod security;
pub(crate) use esc_and_search::*;
pub(crate) use pages::*;
pub(crate) use saving::*;
pub(crate) use security::*;

pub(crate) fn name(who: &str) -> ProviderName {
    ProviderName::new(who).unwrap()
}

/// The providers of the board: a local Ollama and an `openai` on the machine
/// (no key needed), Groq with a key the keyring holds for another address,
/// and `anthropic` with its key set.
pub(crate) fn board_config() -> Config {
    let mut cfg = Config::default();
    let section = |url: &str, engine: Option<Engine>| ProviderConfig {
        protocol: Some(BackendProtocol::OpenAi),
        base_url: Some(url.to_string()),
        engine: engine.map(EngineChoice::Named),
        ..Default::default()
    };
    cfg.add_provider(
        name("Local Ollama"),
        section("http://127.0.0.1:11434/v1", Some(Engine::Ollama)),
    );
    cfg.add_provider(name("openai"), section("http://127.0.0.1:8080/v1", None));
    let mut groq = section("https://api.groq.com/openai/v1", None);
    groq.has_keyring_secret = true;
    cfg.add_provider(name("Groq"), groq);
    cfg.refused_keys
        .insert(name("Groq"), KeyRefusal::OtherAddress);
    cfg.add_provider(
        name("anthropic"),
        ProviderConfig {
            protocol: Some(BackendProtocol::Anthropic),
            ..Default::default()
        },
    );
    cfg.set_resolved_key(
        &name("anthropic"),
        Some(SecretString::from("sk-ant-for-a-test")),
    );
    cfg
}

/// A window over a saver on `cfg`, writing to a file of `dir`, with no agent
/// behind it.
pub(crate) fn backend(cfg: &Config, dir: &Path) -> (Backend, Arc<Saver>) {
    backend_keeping(cfg, dir, Arc::new(MemoryStore::new()))
}

/// [`backend`] with the keyring `store` the test also holds.
pub(crate) fn backend_keeping(
    cfg: &Config,
    dir: &Path,
    store: Arc<dyn agent::credentials::CredentialStore>,
) -> (Backend, Arc<Saver>) {
    let mut writer = ConfigWriter::new(dir.join("config.yaml"));
    writer.set_credentials(store);
    let saver = Arc::new(Saver::new(cfg.clone(), cfg.clone(), writer));
    let backend = Backend {
        saver: saver.clone(),
        bridge: Bridge::new().unwrap(),
        op_tx: None,
        integrations: None,
        workspace: None,
        home: "~/.lulu".to_string(),
    };
    (backend, saver)
}

/// The main window, over a finished turn, with Settings opened on it as the
/// sheet: the window's handle and the sheet.
pub(crate) fn open_settings(
    cx: &mut HeadlessAppContext,
    backend: Backend,
    show: Show,
) -> (WindowHandle<Root>, Entity<SettingsSheet>) {
    cx.update(lulu_app::keymap::bind);
    let (handle, _) = super::palette_help::workspace(cx);
    let settings = cx
        .update(|cx| settings::open_with(backend, show, cx))
        .expect("Settings opens on the main window");
    (handle, settings)
}

pub(crate) fn frame(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
}

pub(crate) fn save(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    out: &Path,
    name: &str,
) {
    frame(cx, handle);
    frame(cx, handle);
    let image = cx
        .capture_screenshot(handle.into())
        .expect("Metal rendering");
    super::golden::record(&image, out, name);
}

/// The Settings sheet board: Providers, Groq's form, its key not used, Test
/// connection answered.
pub(crate) fn providers(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let dir = tempfile::tempdir().unwrap();
    let (backend, _) = backend(&board_config(), dir.path());
    let (handle, settings) = open_settings(&mut cx, backend, Show::provider(name("Groq")));
    cx.update(|cx| {
        settings.update(cx, |settings, cx| {
            settings.set_test(
                Test::standing_at(Some(Outcome {
                    words: "reachable · 12 models".to_string(),
                    reachable: true,
                    problem: None,
                })),
                cx,
            );
        });
    });
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        for part in [
            "settings",
            "settings-sections",
            "providers",
            "providers-list",
            "provider-form",
            "provider-test",
            "provider-test-answer",
            "provider-delete",
        ] {
            assert!(window.try_find(part).is_some(), "{part} is drawn");
        }
        for at in 0..4_usize {
            assert!(
                window.try_find(("provider", at)).is_some(),
                "provider {at} is listed"
            );
        }
    })
    .unwrap();
    cx.update(|cx| {
        let settings = settings.read(cx);
        assert_eq!(settings.section(), Section::Providers);
    });
    save(
        &mut cx,
        handle,
        out,
        if dark {
            "app-settings-providers-dark"
        } else {
            "app-settings-providers-light"
        },
    );
}

/// Editor and notifications, drawn the way the headless boards run: outside an
/// app bundle, so the macOS row says notifications need the Lulu app and offers
/// no button (`app.md` §10).
pub(crate) fn editor(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let dir = tempfile::tempdir().unwrap();
    let (backend, _) = backend(&board_config(), dir.path());
    let (handle, _settings) = open_settings(&mut cx, backend, Show::section(Section::Editor));
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        for part in [
            "editor",
            "editor-notifications",
            "editor-macos",
            "editor-macos-words",
        ] {
            assert!(window.try_find(part).is_some(), "{part} is drawn");
        }
        for button in ["editor-macos-ask", "editor-macos-open"] {
            assert!(
                window.try_find(button).is_none(),
                "{button}: outside a bundle there is nothing to press"
            );
        }
    })
    .unwrap();
    cx.update(|cx| {
        assert_eq!(
            lulu_app::authorization::current(cx),
            lulu_app::authorization::Authorization::NoBundle
        );
    });
    save(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-settings-editor", dark),
    );
}

/// Run the loop and look every 20 ms until `done`, for at most ten seconds.
pub(crate) fn wait_until(
    cx: &mut HeadlessAppContext,
    what: &str,
    mut done: impl FnMut(&mut HeadlessAppContext) -> bool,
) {
    for _ in 0..500 {
        cx.settle();
        if done(cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("waited ten seconds for {what}");
}

/// Scroll the page `id` to its end, where its buttons are when the form is
/// taller than the window.
fn scroll_to_the_end(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, id: &'static str) {
    cx.update_window(handle.into(), |_, window, cx| {
        window.scroll(
            id,
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-2000.))),
            cx,
        );
    })
    .unwrap();
    frame(cx, handle);
}

pub(crate) fn press(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, key: &str) {
    cx.update_window(handle.into(), |_, window, cx| window.press(key, cx))
        .unwrap();
}

/// Type `text` into the box `id` and leave it with `enter`.
pub(crate) fn type_into(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    settings: &Entity<SettingsSheet>,
    id: &str,
    text: &str,
) {
    frame(cx, handle);
    let input = cx
        .update(|cx| settings.read(cx).input_of(id))
        .unwrap_or_else(|| panic!("{id} is drawn"));
    cx.update_window(handle.into(), |_, window, cx| {
        input.update(cx, |state, cx| {
            state.set_value("", window, cx);
            state.focus(window, cx);
        });
        window.input(text, cx);
        window.press("enter", cx);
    })
    .unwrap();
}

/// Every check of this window but its board, in one go (`cargo test -p lulu-app --test
/// screenshots -- settings`).
pub(crate) fn run(context: impl Fn() -> HeadlessAppContext) {
    let out = &super::golden::out_dir();
    a_key_saved_in_the_window_is_the_key_the_tui_finds(context());
    a_secrets_eye_shows_what_was_typed_until_the_box_is_left(context());
    a_project_that_moves_the_address_shows_the_same_words(context());
    every_section_has_its_page(context());
    security_checks(context());
    security_dormant_checks(context());
    io_points_to_security_and_its_button_goes_there(context());
    delete_asks_first(context());
    a_key_job_finishes_when_its_sheet_closes(context());
    pressing_create_saves_the_field_being_typed(context());
    the_editor_is_saved(context());
    the_log_level_is_a_select(context());
    a_switch_row_has_no_word_and_names_itself(context());
    effort_and_thinking_are_two_rows(context(), out);
    the_default_model_is_two_selects(context());
    the_model_select_is_searched(context());
    choosing_a_provider_saves_nothing_until_a_model_is_chosen(context());
    a_list_that_settles_under_the_open_provider_menu_leaves_its_cursor(context());
    esc_in_the_font_menu_shuts_the_menu_and_not_the_sheet(context());
    a_provider_that_fails_shows_a_pill_and_its_details_when_asked(context());
    a_failed_connection_test_is_a_pill_with_details(context());
    the_macos_row_follows_what_macos_says(context());
    for dark in [true, false] {
        the_other_sections(context(), out, dark);
        log_level_menu(context(), out, dark);
        search_drawn(context(), out, dark);
        search_landing(context(), out, dark);
    }
    esc_leaves_a_field_then_closes_the_sheet(context());
    esc_clears_the_search_before_anything_else(context());
    search_finds_a_setting_and_opens_its_section(context());
    search_finds_every_setting_and_enter_goes_to_it(context());
    an_mcp_field_goes_to_a_server_of_its_transport(context());
    strict_tool_calls_goes_to_an_openai_providers_form(context());
    landing_never_replaces_a_new_providers_draft(context());
    landing_on_a_box_that_is_not_drawn_leaves_the_keyboard_in_the_search(context());
    the_scroll_to_a_row_is_dropped_when_the_sheet_has_moved_on(context());
    a_row_the_page_no_longer_draws_is_not_marked(context());
    the_results_list_follows_the_marked_row(context());
    the_index_and_the_pages_agree(context());
    commands_open_their_section(context());
    an_http_servers_bearer_token_is_masked_and_saved(context());
    a_failed_server_is_marked_and_its_form_shows_and_tests_it(context(), out);
    a_servers_key_is_a_masked_box_that_saves_and_forgets(context());
    a_servers_key_under_env_is_one_read_only_line(context());
    a_plugins_key_under_env_waits_for_use(context());
    a_refused_setting_keeps_its_value_and_says_why(context());
}

/// The placeholder of the box `id`, as the window shows it now.
fn placeholder_of(
    cx: &mut HeadlessAppContext,
    settings: &Entity<SettingsSheet>,
    id: &str,
) -> String {
    cx.update(|cx| {
        settings
            .read(cx)
            .placeholder_of(id)
            .expect("the box is drawn")
    })
}

/// [`backend`] with the agent's registry behind it, the way the app starts it,
/// so the capabilities, MCP and Web search pages have what they list.
pub(crate) fn with_registry(cfg: &Config, dir: &Path) -> (Backend, Arc<Saver>) {
    use agent::capabilities_core::Capability;
    let storage = agent::StorageDirs::at(dir);
    let memory = Arc::new(capability_memory::MemoryCapability::in_storage(&storage));
    let mcp = capability_mcp::register();
    let shared: [Arc<dyn Capability>; 2] = [memory, mcp.clone()];
    registry_backend(cfg, dir, lulu_sdk::capabilities::registry(shared), mcp)
}

/// A capability that has settings and is not a slot's, which none of the real
/// ones is: a switch and a text box, to open under its row on Capabilities.
struct Sample;

const SAMPLE_SETTINGS: &[agent::capabilities_core::CapabilitySetting] = &[
    agent::capabilities_core::CapabilitySetting::boolean("fast", "Fast mode", false),
    agent::capabilities_core::CapabilitySetting::text("folder", "Sample folder", "auto", false),
    agent::capabilities_core::CapabilitySetting::positive_integer("limit", "Sample limit", 5)
        .with_max(20),
];

impl agent::capabilities_core::Capability for Sample {
    fn name(&self) -> &'static str {
        "sample"
    }

    fn settings(&self) -> &'static [agent::capabilities_core::CapabilitySetting] {
        SAMPLE_SETTINGS
    }
}

/// [`with_registry`] with [`Sample`] among the capabilities.
fn with_sample_registry(cfg: &Config, dir: &Path) -> (Backend, Arc<Saver>) {
    use agent::capabilities_core::Capability;
    let storage = agent::StorageDirs::at(dir);
    let memory = Arc::new(capability_memory::MemoryCapability::in_storage(&storage));
    let mcp = capability_mcp::register();
    let shared: [Arc<dyn Capability>; 2] = [memory, mcp.clone()];
    let registry = lulu_sdk::capabilities::registry(shared);
    registry.register(|_| Arc::new(Sample));
    registry_backend(cfg, dir, registry, mcp)
}

fn registry_backend(
    cfg: &Config,
    dir: &Path,
    registry: agent::capabilities_core::Registry,
    mcp: Arc<capability_mcp::McpCapability>,
) -> (Backend, Arc<Saver>) {
    let registry = Arc::new(registry);
    let (mut backend, saver) = backend(cfg, dir);
    backend.integrations = Some(settings::Integrations { registry, mcp });
    (backend, saver)
}

/// The board's config with a model chosen, which draws every page whole.
fn whole_config() -> Config {
    let mut cfg = board_config();
    cfg.model = Some("Local Ollama:qwen3-coder".parse().unwrap());
    cfg
}

/// The value of the box `id`, as the window shows it now.
fn value_of(cx: &mut HeadlessAppContext, settings: &Entity<SettingsSheet>, id: &str) -> String {
    cx.update(|cx| {
        settings
            .read(cx)
            .input_of(id)
            .expect("the box is drawn")
            .read(cx)
            .value()
            .to_string()
    })
}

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
    let (handle, settings) = open_settings(&mut cx, backend, Show::section(Section::Mcp));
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
    let home = super::live::process_home();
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
    let mcp = capability_mcp::register();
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
            (mcp_config::Field::Primary, "http://127.0.0.1:1"),
            (mcp_config::Field::Secondary, VARIABLE),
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
    let (handle, _settings) = open_settings(&mut cx, backend, Show::section(Section::Mcp));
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

/// A frame, the next-frame callbacks the sheet asked for (the page scrolling
/// to the row it was taken to), and the frame they ask for.
fn arrive(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    frame(cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.simulate_next_frame(cx);
    })
    .unwrap();
    frame(cx, handle);
}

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

/// Type `query` in the search and take the sheet to the row `section › name`
/// with the keys: `↓` to it, `enter`. Where it goes.
fn go_to(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    settings: &Entity<SettingsSheet>,
    query: &str,
    section: Section,
    name: &str,
) -> Show {
    // The person clicks the field (`esc` may have left it), and types.
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("settings-search", cx);
        settings.update(cx, |settings, cx| settings.set_search(query, window, cx));
    })
    .unwrap();
    frame(cx, handle);
    let rows = cx.update(|cx| settings.read(cx).found());
    let at = rows
        .iter()
        .position(|hit| hit.section == section && hit.row == name)
        .unwrap_or_else(|| panic!("`{query}` finds {section:?} › {name}: {rows:?}"));
    let show = rows[at].show.clone();
    for _ in 0..at {
        press(cx, handle, "down");
    }
    press(cx, handle, "enter");
    arrive(cx, handle);
    cx.update(|cx| {
        assert_eq!(settings.read(cx).section(), section, "`{query}`");
        assert_eq!(settings.read(cx).query(), "", "the field cleared");
        if matches!(show.place, settings::Place::Row(_)) {
            assert!(
                settings.read(cx).marked(),
                "`{query}`: the page drew the row it was taken to"
            );
        }
    });
    show
}

/// The search finds every row a page draws (`app.md` §10), and `enter` takes
/// the sheet to it: a switch row scrolled into view and marked, a text box
/// given the keyboard, a provider's form, a capability and its settings.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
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
    let (handle, settings) = open_settings(&mut cx, backend, Show::section(Section::Providers));
    frame(&mut cx, handle);

    // A switch row of a page that fits: `sound` finds it under its section
    // and `enter` opens the page with the row marked and in view.
    go_to(
        &mut cx,
        handle,
        &settings,
        "sound",
        Section::Editor,
        "Sound",
    );
    assert!(in_view(&mut cx, handle, "editor-sound", "editor"));
    assert!(landed_in(&mut cx, handle, &settings, "editor"));

    // A text box far down a long page: the page scrolls to it and the box
    // has the keyboard.
    go_to(
        &mut cx,
        handle,
        &settings,
        "experiment",
        Section::Logs,
        "Experiment ID",
    );
    assert!(in_view(&mut cx, handle, "telemetry-experiment", "logs"));
    assert!(landed_in(&mut cx, handle, &settings, "logs"));
    assert!(
        has_keyboard(&mut cx, handle, &settings, "a.experiment"),
        "the box has the keyboard"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        assert!(settings.read(cx).editing(window, cx));
    })
    .unwrap();
    press(&mut cx, handle, "escape");
    cx.update(|cx| assert!(settings::current(cx).is_some(), "esc left the box"));

    // The provider form's field: `api key` finds it, and the box takes the
    // keyboard.
    go_to(
        &mut cx,
        handle,
        &settings,
        "api key",
        Section::Providers,
        "API key",
    );
    assert!(has_keyboard(&mut cx, handle, &settings, "p.key"));
    assert!(in_view(&mut cx, handle, "provider-key", "provider-form"));
    assert!(landed_in(&mut cx, handle, &settings, "provider-form"));

    // A provider is found by its name and opens its form.
    go_to(
        &mut cx,
        handle,
        &settings,
        "groq",
        Section::Providers,
        "Groq",
    );
    assert_eq!(value_of(&mut cx, &settings, "p.name"), "Groq");

    // The Effort page's groups, drawn for the default model.
    go_to(
        &mut cx,
        handle,
        &settings,
        "thinking",
        Section::Effort,
        "Thinking",
    );
    assert!(landed_in(&mut cx, handle, &settings, "effort"));

    // An MCP server by its name, and a field of its form: the form opens.
    let id = agent::mcp_config::server_ids(&saver.global()).remove(0);
    go_to(&mut cx, handle, &settings, &id, Section::Mcp, &id);
    assert!(cx
        .update_window(handle.into(), |_, window, _| {
            window.try_find("mcp.primary").is_some()
        })
        .unwrap());
    go_to(
        &mut cx,
        handle,
        &settings,
        "bearer token",
        Section::Mcp,
        "Bearer token",
    );
    assert!(has_keyboard(&mut cx, handle, &settings, "i.mcp.token"));
    assert!(landed_in(&mut cx, handle, &settings, "mcp-form"));

    // A capability by its name is marked on its page and in view.
    let config = saver.config();
    let nodes = agent::capability_rows::build_rows(&config, &registry);
    let capability = nodes
        .iter()
        .find_map(|node| match node {
            agent::capability_rows::Row::Capability { level: 0, cap } => Some(cap.name.clone()),
            _ => None,
        })
        .expect("the registry lists a capability");
    go_to(
        &mut cx,
        handle,
        &settings,
        &capability,
        Section::Capabilities,
        &capability,
    );
    assert!(landed_in(&mut cx, handle, &settings, "capabilities"));
    // A setting of a capability that is not a slot's: landing on it opens the
    // capability's settings under its row (closed until now) and puts its box
    // in view, with the keyboard; a switch of them is marked and in view.
    let show = go_to(
        &mut cx,
        handle,
        &settings,
        "sample folder",
        Section::Capabilities,
        "Sample folder",
    );
    let settings::Place::Row(spot) = show.place else {
        panic!("a row");
    };
    assert!(
        matches!(spot.needs, settings::Needs::Expanded(_)),
        "landing expands it"
    );
    assert!(landed_in(&mut cx, handle, &settings, "capabilities"));
    assert!(has_keyboard(
        &mut cx,
        handle,
        &settings,
        "i.set:sample/folder"
    ));
    go_to(
        &mut cx,
        handle,
        &settings,
        "fast mode",
        Section::Capabilities,
        "Fast mode",
    );
    assert!(landed_in(&mut cx, handle, &settings, "capabilities"));

    // The sheet holds no value: `none` is what the palette shows for an empty
    // effort, and the effort is set here, so Reasoning is not a row it finds.
    cx.update_window(handle.into(), |_, window, cx| {
        settings.update(cx, |settings, cx| settings.set_search("none", window, cx));
    })
    .unwrap();
    frame(&mut cx, handle);
    let rows = cx.update(|cx| settings.read(cx).found());
    assert!(
        rows.iter()
            .all(|hit| !(hit.section == Section::Effort && hit.row == "Reasoning")),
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
            section: Some(Section::Mcp),
            place: settings::Place::Server("local".to_string()),
        },
    );
    frame(&mut cx, handle);
    assert_eq!(value_of(&mut cx, &settings, "i.mcp.map"), "KEPT=in-env");
    go_to(
        &mut cx,
        handle,
        &settings,
        "headers",
        Section::Mcp,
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
    go_to(&mut cx, handle, &settings, "env", Section::Mcp, "Env");
    assert_eq!(value_of(&mut cx, &settings, "i.mcp.map"), "KEPT=in-env");
    assert!(has_keyboard(&mut cx, handle, &settings, "i.mcp.map"));
    // A field both transports have is the open server's, whichever it is.
    go_to(
        &mut cx,
        handle,
        &settings,
        "trusted",
        Section::Mcp,
        "Trusted",
    );
    assert_eq!(value_of(&mut cx, &settings, "i.mcp.map"), "KEPT=in-env");

    // With only a stdio server, Headers is not a row the sheet can show.
    let dir = tempfile::tempdir().unwrap();
    let (sheet_backend, _) = backend(
        &servers(serde_json::json!({ "local": { "transport": "stdio", "command": "x" } })),
        dir.path(),
    );
    let (handle, settings) = open_settings(&mut cx, sheet_backend, Show::section(Section::Mcp));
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
        Section::Providers,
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
        Section::Providers,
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
        open_settings(&mut cx, sheet_backend, Show::section(Section::Providers));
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
        open_settings(&mut cx, sheet_backend, Show::section(Section::Providers));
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
        Section::Providers,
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
                    section: Some(Section::Defaults),
                    place: settings::Place::Row(settings::Spot {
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

/// The page scrolls to the row a search took the sheet to in the frame after
/// the one that laid it out; a sheet taken to another section in between keeps
/// that page at its top.
pub(crate) fn the_scroll_to_a_row_is_dropped_when_the_sheet_has_moved_on(
    mut cx: HeadlessAppContext,
) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (sheet_backend, saver) = with_sample_registry(&whole_config(), dir.path());
    let registry = sheet_backend
        .integrations
        .as_ref()
        .unwrap()
        .registry
        .clone();
    // The last capability, at the foot of the longest page.
    let last = agent::capability_rows::build_rows(&saver.config(), &registry).len() - 1;
    let (handle, settings) =
        open_settings(&mut cx, sheet_backend, Show::section(Section::Capabilities));
    frame(&mut cx, handle);
    let land = |cx: &mut HeadlessAppContext| {
        cx.update_window(handle.into(), |_, window, cx| {
            settings.update(cx, |settings, cx| {
                settings.show(
                    &Show {
                        section: Some(Section::Capabilities),
                        place: settings::Place::Row(settings::Spot {
                            id: ("capability", last).into(),
                            field: None,
                            needs: settings::Needs::Nothing,
                        }),
                    },
                    window,
                    cx,
                );
            });
        })
        .unwrap();
        frame(cx, handle);
    };
    // The row is far down: arriving scrolls the page.
    land(&mut cx);
    arrive(&mut cx, handle);
    assert!(cx.update(|cx| settings.read(cx).scrolled()) > px(0.));

    // From the top of the page again, moved on to another page between the
    // two frames: that page stays at its top.
    cx.update_window(handle.into(), |_, window, cx| {
        settings.update(cx, |settings, cx| {
            settings.show(&Show::section(Section::Logs), window, cx);
        });
    })
    .unwrap();
    frame(&mut cx, handle);
    land(&mut cx);
    cx.update_window(handle.into(), |_, window, cx| {
        settings.update(cx, |settings, cx| {
            settings.show(&Show::section(Section::Logs), window, cx);
        });
    })
    .unwrap();
    arrive(&mut cx, handle);
    cx.update(|cx| {
        assert_eq!(settings.read(cx).section(), Section::Logs);
        assert_eq!(settings.read(cx).scrolled(), px(0.));
    });
}

/// A row the page being drawn does not draw is not marked, though the search
/// aimed at it and an earlier frame drew it: the provider it was found in
/// changes protocol (outside the window) with the row still aimed at.
pub(crate) fn a_row_the_page_no_longer_draws_is_not_marked(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (sheet_backend, saver) = backend(&board_config(), dir.path());
    let (handle, settings) = open_settings(&mut cx, sheet_backend, Show::provider(name("Groq")));
    frame(&mut cx, handle);
    go_to(
        &mut cx,
        handle,
        &settings,
        "strict",
        Section::Providers,
        "Strict tool calls",
    );
    assert!(cx.update(|cx| settings.read(cx).marked()));
    assert_eq!(value_of(&mut cx, &settings, "p.name"), "Groq");
    saver.with_docs(|cfg, global, _| {
        for config in [cfg, global] {
            Arc::make_mut(config)
                .providers
                .get_mut(&name("Groq"))
                .expect("Groq is configured")
                .protocol = Some(BackendProtocol::Anthropic);
        }
    });
    cx.update_window(handle.into(), |_, window, cx| {
        settings.update(cx, |_, cx| cx.notify());
        window.refresh();
    })
    .unwrap();
    frame(&mut cx, handle);
    assert!(
        !cx.update(|cx| settings.read(cx).marked()),
        "its form draws no Strict tool calls now"
    );
}

/// `↑ ↓` over the results scroll the list to the marked row, down and back
/// up, as the file dialog's list follows its focus (§9.14).
pub(crate) fn the_results_list_follows_the_marked_row(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (backend, _) = with_registry(&whole_config(), dir.path());
    let (handle, settings) = open_settings(&mut cx, backend, Show::section(Section::Providers));
    cx.update_window(handle.into(), |_, window, cx| {
        settings.update(cx, |settings, cx| settings.set_search("e", window, cx));
    })
    .unwrap();
    frame(&mut cx, handle);
    let rows = cx.update(|cx| settings.read(cx).found()).len();
    assert!(rows > 40, "`e` finds a list taller than the sheet: {rows}");
    let visible = |cx: &mut HeadlessAppContext, at: usize| {
        cx.update_window(handle.into(), |_, window, _| {
            let list = window.find("settings-section-list").bounds();
            let row = window.find(("settings-found", at)).bounds();
            list.top() <= row.top() && row.bottom() <= list.bottom()
        })
        .unwrap()
    };
    assert!(visible(&mut cx, 0));
    assert!(!visible(&mut cx, 30), "row 30 is below the fold");
    for _ in 0..30 {
        press(&mut cx, handle, "down");
    }
    frame(&mut cx, handle);
    cx.update(|cx| assert_eq!(settings.read(cx).found_at(), 30));
    assert!(visible(&mut cx, 30), "the marked row scrolled into view");
    assert!(!visible(&mut cx, 0), "the list moved");
    for _ in 0..30 {
        press(&mut cx, handle, "up");
    }
    frame(&mut cx, handle);
    assert!(visible(&mut cx, 0), "and back up to the first row");
}

/// The family of a choice list's id: `permission` for `("permission", 2)`.
fn family(id: &gpui_kit::ElementId) -> Option<String> {
    match id {
        gpui_kit::ElementId::Name(name) | gpui_kit::ElementId::NamedInteger(name, _) => {
            Some(name.to_string())
        }
        _ => None,
    }
}

/// The index and the pages are kept in step (`settings::index`): every page is
/// drawn, with a config that shows it whole, and what it drew is compared with
/// the index. Whatever a page draws that the search can take you to (a row or a
/// field, a heading, a list of choices) must be in the index, a row or field
/// under the label it shows; every row the index names must be drawn, and a
/// row with a text box must have that box. What is left out on purpose is
/// named here, with why.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn the_index_and_the_pages_agree(mut cx: HeadlessAppContext) {
    use agent::capabilities_core::CapabilityGroup;
    use lulu_app::views::settings::index::{self, Place};
    use lulu_app::views::settings::kit::{self, Part};

    // Choice lists the index holds no row of their own for: the Protocol and
    // Engine lists are the open menus of the fields the index names.
    const NOT_INDEXED_CHOICES: [&str; 2] = ["protocol-choice", "engine-choice"];

    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (backend, saver) = with_sample_registry(&whole_config(), dir.path());
    saver.with_docs(|cfg, global, writer| {
        agent::mcp_config::add_server(cfg, global, writer, agent::mcp_config::STDIO);
        agent::mcp_config::add_server(cfg, global, writer, agent::mcp_config::HTTP);
    });
    let registry = backend.integrations.as_ref().unwrap().registry.clone();
    let all = index::settings(
        &saver.config(),
        &saver.global(),
        Some(&registry),
        // What the page reads with no session in front: lulu's global folder
        // and the configured profile's.
        &settings::skills::Found::read(
            &saver.config(),
            settings::skills::SkillsAt {
                profile: saver.config().profile(),
                folders: Vec::new(),
            },
        ),
        &settings::plugins::Found::read(
            &saver.config(),
            settings::skills::SkillsAt {
                profile: saver.config().profile(),
                folders: Vec::new(),
            },
        ),
        "~/.lulu",
        // No session in front: the Context page draws no session's rows.
        index::Front::default(),
    );
    let (handle, settings) = open_settings(&mut cx, backend, Show::default());
    for section in Section::ALL {
        let rows: Vec<_> = all
            .iter()
            .filter(|setting| setting.section == section)
            .filter_map(|setting| match &setting.show.place {
                Place::Row(spot) => Some((setting, spot)),
                _ => None,
            })
            .collect();
        // What each form needs to show every field: an OpenAI-protocol
        // provider has the strict switch; the two transports differ; a
        // capability's settings are open under it one at a time.
        let mut shows = vec![Show::section(section)];
        match section {
            Section::Providers => shows = vec![Show::provider(name("openai"))],
            Section::Mcp => {
                shows = agent::mcp_config::server_ids(&saver.global())
                    .into_iter()
                    .map(|id| Show {
                        section: Some(section),
                        place: Place::Server(id),
                    })
                    .collect();
            }
            Section::Capabilities => {
                shows.extend(
                    rows.iter()
                        .filter(|(_, spot)| matches!(spot.needs, index::Needs::Expanded(_)))
                        .map(|(setting, _)| Show {
                            section: Some(section),
                            place: setting.show.place.clone(),
                        }),
                );
            }
            _ => {}
        }
        let mut drawn = Vec::new();
        for show in shows {
            cx.update_window(handle.into(), |_, window, cx| {
                settings.update(cx, |settings, cx| settings.show(&show, window, cx));
            })
            .unwrap();
            frame(&mut cx, handle);
            drawn.extend(kit::recording(|| frame(&mut cx, handle)).1);
        }
        // Web search lists the installed search plugins; with none (as here)
        // it draws only the note that says so.
        assert!(
            !drawn.is_empty() || section == Section::WebSearch,
            "{section:?} drew nothing"
        );
        // Everything drawn that a search can take you to is in the index.
        for part in &drawn {
            let named = |setting: &index::Setting, spot: &index::Spot| {
                spot.id == part.id && setting.name == part.label
            };
            let covered = match part.part {
                Part::Row | Part::Field => rows.iter().any(|(setting, spot)| named(setting, spot)),
                Part::Heading => {
                    rows.iter().any(|(_, spot)| spot.id == part.id)
                        // Capabilities names its groups: sorting, not settings.
                        || CapabilityGroup::ALL
                            .iter()
                            .any(|group| group.as_str().eq_ignore_ascii_case(&part.label))
                }
                Part::Choice => {
                    let list = family(&part.id);
                    list.as_ref().is_some_and(|list| {
                        NOT_INDEXED_CHOICES.contains(&list.as_str())
                            || rows
                                .iter()
                                .any(|(_, spot)| family(&spot.id).as_ref() == Some(list))
                    })
                }
            };
            assert!(
                covered,
                "{section:?} draws {:?} ({}, {:?}) that the index does not name",
                part.id, part.label, part.part
            );
        }
        // Every row the index names for this page is drawn, under the label the
        // index gives it where it is a row, a field or a heading (the first
        // row of a list of choices is named for the list, not by its label).
        for (setting, spot) in &rows {
            let here: Vec<_> = drawn.iter().filter(|part| part.id == spot.id).collect();
            assert!(
                !here.is_empty(),
                "{section:?}: the index names {:?} ({}), which no page draws",
                spot.id,
                setting.name
            );
            assert!(
                here.iter()
                    .any(|part| part.part == Part::Choice || part.label == setting.name),
                "{section:?}: {:?} is drawn under {:?}, not {}",
                spot.id,
                here.iter().map(|part| &part.label).collect::<Vec<_>>(),
                setting.name
            );
            if let Some(key) = &spot.field {
                assert!(
                    cx.update(|cx| settings.read(cx).input_of(key)).is_some(),
                    "{section:?}: {:?} names the text box {key}, which is not drawn",
                    spot.id
                );
            }
        }
    }
}

/// A key a server the user configured is owed is a masked box on the server's
/// form, under its label: it is saved to the keyring when the box is left, the
/// box empties (the key is never shown) and asks for a new one, the line under
/// it reads `Set`, and **Forget** clears the entry. The key is in no box, note,
/// status line or file.
pub(crate) fn a_servers_key_is_a_masked_box_that_saves_and_forgets(mut cx: HeadlessAppContext) {
    use agent::credentials::CredentialStore as _;
    const VALUE: &str = "mine-0123456789abcdef-THE-KEY";
    const ACCOUNT: &str = "mcp:mine:MINE_KEY";
    const BOX: &str = "i.key:mcp:mine:MINE_KEY";
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = board_config();
    cfg.capabilities.insert(
        "mcp".to_string(),
        agent::config::schema::CapabilityEntry {
            enabled: true,
            configurations: [(
                "servers".to_string(),
                serde_json::json!({"mine": {"transport": "stdio", "command": "my-server",
                    "secrets": [{"env": "MINE_KEY", "label": "Mine key",
                                 "url": "https://example.com/keys"}]}}),
            )]
            .into_iter()
            .collect(),
        },
    );
    let store = Arc::new(MemoryStore::new());
    let (backend, saver) = backend_keeping(&cfg, dir.path(), store.clone());
    let (handle, settings) = open_settings(&mut cx, backend, Show::section(Section::Mcp));
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("mcp-server", 0usize), cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    // The line under the box: the key's state in a word, and where to get one.
    let key_note = |cx: &mut HeadlessAppContext| {
        let field: gpui_kit::ElementId = (
            gpui_kit::ElementId::from("server-key"),
            "key:mcp:mine:MINE_KEY".to_string(),
        )
            .into();
        super::sidebar::label_of(cx, handle, (field, "note"))
    };
    assert_eq!(placeholder_of(&mut cx, &settings, BOX), "Paste the key");
    assert_eq!(key_note(&mut cx), "Missing · Get a key at example.com");
    assert_eq!(value_of(&mut cx, &settings, BOX), "");

    type_into(&mut cx, handle, &settings, BOX, VALUE);
    wait_until(&mut cx, "the key to be written", |_| {
        store.get(ACCOUNT).is_ok_and(|held| held.is_some())
    });
    frame(&mut cx, handle);
    assert_eq!(
        agent::credentials::ExposeSecret::expose_secret(&store.get(ACCOUNT).unwrap().unwrap()),
        VALUE
    );
    assert_eq!(
        value_of(&mut cx, &settings, BOX),
        "",
        "a key is never shown"
    );
    assert_eq!(placeholder_of(&mut cx, &settings, BOX), "Paste a new key");
    assert_eq!(key_note(&mut cx), "Set · Get a key at example.com");
    let said = cx.update(|cx| settings.read(cx).status().cloned());
    assert_eq!(
        said.map(|(_, words)| words),
        Some(agent::server_keys::saved_words("Mine key"))
    );

    // Forget clears the entry.
    scroll_to_the_end(&mut cx, handle, "mcp-form");
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(
            (
                gpui_kit::ElementId::from("server-key-forget"),
                "key:mcp:mine:MINE_KEY".to_string(),
            ),
            cx,
        );
    })
    .unwrap();
    wait_until(&mut cx, "the key to be forgotten", |_| {
        store.get(ACCOUNT).is_ok_and(|held| held.is_none())
    });
    frame(&mut cx, handle);
    assert_eq!(placeholder_of(&mut cx, &settings, BOX), "Paste the key");
    assert_eq!(key_note(&mut cx), "Missing · Get a key at example.com");

    // Nothing the window drew or wrote holds the key.
    saver.flush().unwrap();
    let file = std::fs::read_to_string(dir.path().join("config.yaml")).unwrap_or_default();
    assert!(!file.contains(VALUE), "{file}");
    let said = cx.update(|cx| settings.read(cx).status().cloned());
    assert!(!format!("{said:?}").contains(VALUE));
}

/// A store that leaves the OS keyring alone by the person's choice
/// (`key_store: env`), and holds nothing.
struct KeyringOff;

impl agent::credentials::CredentialStore for KeyringOff {
    fn get(
        &self,
        _account: &str,
    ) -> Result<Option<SecretString>, agent::credentials::CredentialError> {
        Err(self.refusal())
    }

    fn set(
        &self,
        _account: &str,
        _secret: &SecretString,
    ) -> Result<(), agent::credentials::CredentialError> {
        Err(self.refusal())
    }

    fn delete(&self, _account: &str) -> Result<(), agent::credentials::CredentialError> {
        Err(self.refusal())
    }

    fn is_available(&self) -> bool {
        false
    }

    fn off_because(&self) -> Option<&str> {
        Some("key_store: env")
    }
}

impl KeyringOff {
    fn refusal(&self) -> agent::credentials::CredentialError {
        agent::credentials::CredentialError::Off("the OS keyring is off".to_string())
    }
}

/// Where the keyring is off by choice a server's key is read from lulu's
/// environment, and its field is one read-only line: where it comes from and
/// whether it is set, with the address to get it at under it, and no box, no
/// eye and no **Forget**. The variable the user's config maps it to is the one
/// named. The key is in no line or file.
pub(crate) fn a_servers_key_under_env_is_one_read_only_line(mut cx: HeadlessAppContext) {
    const VARIABLE: &str = "LULU_APP_ENVTEST_MINE_KEY";
    const SOURCE: &str = "LULU_APP_ENVTEST_MINE_SOURCE";
    const VALUE: &str = "mine-env-0123456789abcdef-THE-KEY";
    const BOX: &str = "i.key:mcp:mine:LULU_APP_ENVTEST_MINE_KEY";
    std::env::remove_var(VARIABLE);
    std::env::remove_var(SOURCE);
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = board_config();
    cfg.capabilities.insert(
        "mcp".to_string(),
        agent::config::schema::CapabilityEntry {
            enabled: true,
            configurations: [
                (
                    "servers".to_string(),
                    serde_json::json!({"mine": {"transport": "stdio", "command": "my-server",
                        "secrets": [{"env": VARIABLE, "label": "Mine key",
                                     "url": "https://example.com/keys"}]}}),
                ),
                (
                    "secret_env".to_string(),
                    serde_json::json!({"mine": {VARIABLE: SOURCE}}),
                ),
            ]
            .into_iter()
            .collect(),
        },
    );
    let (backend, saver) = backend_keeping(&cfg, dir.path(), Arc::new(KeyringOff));
    let (handle, settings) = open_settings(&mut cx, backend, Show::section(Section::Mcp));
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("mcp-server", 0usize), cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    let field: gpui_kit::ElementId = (
        gpui_kit::ElementId::from("server-key"),
        format!("key:mcp:mine:{VARIABLE}"),
    )
        .into();
    let line =
        |cx: &mut HeadlessAppContext| super::sidebar::label_of(cx, handle, (field.clone(), "line"));
    assert_eq!(
        line(&mut cx),
        format!("From ${SOURCE} · not set — export it before starting lulu")
    );
    assert_eq!(
        super::sidebar::label_of(&mut cx, handle, (field.clone(), "note")),
        "Get a key at example.com"
    );
    assert!(
        cx.update(|cx| settings.read(cx).input_of(BOX)).is_none(),
        "no box to type in"
    );
    let forget: gpui_kit::ElementId = (
        gpui_kit::ElementId::from("server-key-forget"),
        format!("key:mcp:mine:{VARIABLE}"),
    )
        .into();
    assert!(!super::boards::has(&mut cx, handle, forget));

    // Exported, the same line says it is set.
    std::env::set_var(SOURCE, VALUE);
    frame(&mut cx, handle);
    assert_eq!(line(&mut cx), format!("From ${SOURCE} · set"));
    std::env::remove_var(SOURCE);

    saver.flush().unwrap();
    let file = std::fs::read_to_string(dir.path().join("config.yaml")).unwrap_or_default();
    assert!(!file.contains(VALUE), "{file}");
}

/// Where the keyring is off by choice a plugin's key is read from nothing until
/// the person allows it: its line says so, and **Use $VAR** beside it is the one
/// act that writes the mapping to the user's own config, after which the line
/// says where the key is read from and **Stop using $VAR** takes it back.
pub(crate) fn a_plugins_key_under_env_waits_for_use(mut cx: HeadlessAppContext) {
    const VARIABLE: &str = "APP_ENVTEST_PLUGIN_KEY";
    const ACCOUNT: &str = "key:mcp:lulu-env/local:APP_ENVTEST_PLUGIN_KEY";
    std::env::remove_var(VARIABLE);
    super::sheets::plugins_home();
    super::sheets::keyed_plugin(
        "lulu-env",
        "A plugin whose server is owed a key",
        VARIABLE,
        "Env key",
        "https://example.com/keys",
    );
    let dir = tempfile::tempdir().unwrap();
    let (backend, saver) = backend_keeping(&board_config(), dir.path(), Arc::new(KeyringOff));
    let (handle, _settings) = open_settings(&mut cx, backend, Show::section(Section::Mcp));
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("mcp-server", 0usize), cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    let field: gpui_kit::ElementId =
        (gpui_kit::ElementId::from("server-key"), ACCOUNT.to_string()).into();
    let line =
        |cx: &mut HeadlessAppContext| super::sidebar::label_of(cx, handle, (field.clone(), "line"));
    let button: gpui_kit::ElementId = (
        gpui_kit::ElementId::from("server-key-use"),
        ACCOUNT.to_string(),
    )
        .into();
    assert_eq!(
        line(&mut cx),
        format!("Not read until you allow it: Use ${VARIABLE}")
    );
    assert_eq!(
        super::sidebar::label_of(&mut cx, handle, button.clone()),
        format!("Use ${VARIABLE}")
    );
    assert_eq!(
        saver.config().capability_config_value("mcp", "secret_env"),
        None
    );

    // Pressing it is the consent.
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(button.clone(), cx);
    })
    .unwrap();
    wait_until(&mut cx, "the mapping to be saved", |_| {
        saver
            .config()
            .capability_config_value("mcp", "secret_env")
            .is_some()
    });
    frame(&mut cx, handle);
    assert_eq!(
        saver.config().capability_config_value("mcp", "secret_env"),
        Some(&serde_json::json!({
            "lulu-env/local": {VARIABLE: VARIABLE}
        }))
    );
    assert_eq!(
        line(&mut cx),
        format!("From ${VARIABLE} · not set — export it before starting lulu")
    );
    assert_eq!(
        super::sidebar::label_of(&mut cx, handle, button.clone()),
        format!("Stop using ${VARIABLE}")
    );

    // And taking it back.
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(button.clone(), cx);
    })
    .unwrap();
    wait_until(&mut cx, "the mapping to be taken back", |_| {
        saver
            .config()
            .capability_config_value("mcp", "secret_env")
            .is_none()
    });
    frame(&mut cx, handle);
    assert_eq!(
        line(&mut cx),
        format!("Not read until you allow it: Use ${VARIABLE}")
    );
}

/// What a list of a provider says, for a scripted Defaults page.
fn list_of(provider: &str, state: agent::model_ops::ModelListState) -> agent::model_ops::ModelList {
    agent::model_ops::ModelList {
        provider: name(provider),
        state: Arc::new(std::sync::Mutex::new(state)),
        fetch: None,
        words: agent::present::Frontend::App,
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
    open_section(cx, handle, Section::Defaults);
    (handle, settings, saver, dir)
}

/// Press the section `section` in the sheet's list, and draw what it shows.
fn open_section(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, section: Section) {
    frame(cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("settings-section", section as usize), cx);
    })
    .unwrap();
    frame(cx, handle);
    frame(cx, handle);
}

fn click(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, id: &'static str) {
    cx.update_window(handle.into(), |_, window, cx| window.click(id, cx))
        .unwrap();
    frame(cx, handle);
}

fn shown(
    cx: &mut HeadlessAppContext,
    settings: &Entity<SettingsSheet>,
) -> (Option<String>, Option<String>) {
    cx.update(|cx| {
        let settings = settings.read(cx);
        (
            settings.default_provider_shown(cx),
            settings.default_model_shown(cx),
        )
    })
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
    open_section(&mut cx, handle, Section::Permissions);
    open_section(&mut cx, handle, Section::Defaults);
    assert_eq!(
        shown(&mut cx, &settings),
        (Some(next.to_string()), Some(saved.id)),
        "back on the default"
    );
}

/// A provider that fails shows its trouble as a short pill, with the raw words
/// behind it only when they are asked for, as an MCP server does; one with
/// nothing behind its words is a pill that does not open. A default whose
/// provider is down still shows its model.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn a_provider_that_fails_shows_a_pill_and_its_details_when_asked(
    mut cx: HeadlessAppContext,
) {
    use agent::model_ops::ModelListState::{Error, Loading};
    use agent::present::{HIDE_ERROR_LABEL, SHOW_ERROR_LABEL};
    use agent::provider_ops::Problem;
    const RAW: &str = "error sending request for url (http://127.0.0.1:11434/v1/models)";
    const RAW_GROQ: &str = "401 Unauthorized: invalid api key";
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
                Error(Problem {
                    summary: "Not reachable at 127.0.0.1:11434".to_string(),
                    detail: Some(RAW.to_string()),
                }),
            ),
            list_of(
                "Groq",
                Error(Problem {
                    summary: "The key was refused (401)".to_string(),
                    detail: Some(RAW_GROQ.to_string()),
                }),
            ),
            list_of("anthropic", Error(Problem::plain("No API key"))),
            list_of("openai", loaded(&[])),
            list_of("lab", Loading),
        ],
    );
    // The default's provider is down: its model is still the select's.
    assert_eq!(
        shown(&mut cx, &settings),
        (
            Some("Local Ollama".to_string()),
            Some("qwen3-coder".to_string())
        )
    );
    assert!(
        !menu_opens(&mut cx, handle, "defaults-model-select"),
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
    click(&mut cx, handle, "defaults-problem");
    cx.update_window(handle.into(), |_, window, _| {
        assert_eq!(
            window.find("defaults-problem").label(),
            Some(HIDE_ERROR_LABEL)
        );
        assert_eq!(
            window.find("defaults-problem-details").label(),
            Some(RAW),
            "the details are the raw words"
        );
    })
    .unwrap();
    // Browsing another provider that fails, with the details open, shuts them:
    // they were the first one's, and the new pill says what it opens.
    let names = cfg.provider_names();
    let browse = |cx: &mut HeadlessAppContext, provider: &str| {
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
    };
    browse(&mut cx, "Groq");
    cx.update_window(handle.into(), |_, window, _| {
        assert_eq!(
            window.find("defaults-problem").label(),
            Some(SHOW_ERROR_LABEL),
            "the other provider's pill is shut"
        );
        assert!(window.try_find("defaults-problem-details").is_none());
    })
    .unwrap();
    click(&mut cx, handle, "defaults-problem");
    cx.update_window(handle.into(), |_, window, _| {
        assert_eq!(
            window.find("defaults-problem-details").label(),
            Some(RAW_GROQ)
        );
    })
    .unwrap();
    click(&mut cx, handle, "defaults-problem");
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("defaults-problem-details").is_none());
    })
    .unwrap();
    assert_eq!(saver.config().model, whole_config().model, "nothing saved");

    // Fix in Providers on a provider that is browsed, not the default, lands on
    // that provider's form.
    click(&mut cx, handle, "default-fix");
    frame(&mut cx, handle);
    assert_eq!(
        cx.update(|cx| settings.read(cx).section()),
        Section::Providers
    );
    assert_eq!(value_of(&mut cx, &settings, "p.name"), "Groq");
    open_section(&mut cx, handle, Section::Defaults);

    // Fix in Providers lands on that provider's form.
    click(&mut cx, handle, "default-fix");
    frame(&mut cx, handle);
    assert_eq!(
        cx.update(|cx| settings.read(cx).section()),
        Section::Providers
    );
    assert_eq!(value_of(&mut cx, &settings, "p.name"), "Local Ollama");
    open_section(&mut cx, handle, Section::Defaults);

    // Browsing a provider with nothing more to say than its words: a pill that
    // does not open. One that lists no model, or is loading, has no pill.
    browse(&mut cx, "anthropic");
    cx.update_window(handle.into(), |_, window, _| {
        let pill = window.find("defaults-problem");
        assert_eq!(pill.label(), Some("No API key"), "nothing to open");
    })
    .unwrap();
    click(&mut cx, handle, "defaults-problem");
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("defaults-problem-details").is_none());
    })
    .unwrap();
    assert!(!menu_opens(&mut cx, handle, "defaults-model-select"));
    browse(&mut cx, "openai");
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("defaults-problem").is_none(), "no pill");
        assert!(window.try_find("default-fix").is_some(), "but a way to fix");
    })
    .unwrap();
    assert!(!menu_opens(&mut cx, handle, "defaults-model-select"));
    browse(&mut cx, "lab");
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("defaults-problem").is_none());
        assert!(window.try_find("default-fix").is_none(), "still loading");
    })
    .unwrap();
    assert!(!menu_opens(&mut cx, handle, "defaults-model-select"));
}

/// A connection test that fails is a pill under the buttons, with the raw
/// words behind it only when they are asked for; choosing another provider
/// closes them.
pub(crate) fn a_failed_connection_test_is_a_pill_with_details(mut cx: HeadlessAppContext) {
    use agent::present::{HIDE_ERROR_LABEL, SHOW_ERROR_LABEL};
    use agent::provider_ops::Problem;
    const RAW: &str = "error sending request for url (https://api.groq.com/openai/v1/models)";
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (backend, _) = backend(&board_config(), dir.path());
    let (handle, settings) = open_settings(&mut cx, backend, Show::provider(name("Groq")));
    cx.update(|cx| {
        settings.update(cx, |settings, cx| {
            settings.set_test(
                Test::standing_at(Some(Outcome {
                    words: format!("could not connect: {RAW}"),
                    reachable: false,
                    problem: Some(Problem {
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
                Test::standing_at(Some(Outcome {
                    words: "could not connect".to_string(),
                    reachable: false,
                    problem: Some(Problem {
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
    use agent::provider_ops::Problem;
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, _settings, _saver, _dir) = defaults_window(
        &mut cx,
        &whole_config(),
        vec![
            list_of(
                "Local Ollama",
                Error(Problem {
                    summary: "Not reachable at 127.0.0.1:11434".to_string(),
                    detail: Some(
                        "error sending request for url (http://127.0.0.1:11434/v1/models)"
                            .to_string(),
                    ),
                }),
            ),
            list_of("openai", loaded(&["gpt-5.5", "gpt-5.5-mini"])),
            list_of("Groq", Error(Problem::plain("No API key"))),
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
        &super::golden::named("app-settings-defaults-problem", dark),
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
    use agent::provider_ops::Problem;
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
    *settling.lock().unwrap() = ModelListState::Error(Problem::plain("Not reachable"));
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
    let (handle, _settings) = open_settings(&mut cx, backend, Show::section(Section::Appearance));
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
