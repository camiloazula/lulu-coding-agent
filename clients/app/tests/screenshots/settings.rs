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
use agent::provider_ops::connection_test::{Test, TestVerdict};
use agent::{BackendProtocol, Config, ProviderName};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::bridge::Bridge;
use lulu_app::nav_sections::NavSection;
use lulu_app::settings::Saver;
use lulu_app::views::settings::{self, SettingsBackend, SettingsSheet, Show};

#[path = "settings/esc_and_search.rs"]
mod esc_and_search;
#[path = "settings/keys.rs"]
mod keys;
#[path = "settings/landing.rs"]
mod landing;
#[path = "settings/mcp.rs"]
mod mcp;
#[path = "settings/pages.rs"]
mod pages;
#[path = "settings/providers.rs"]
mod providers;
#[path = "settings/results.rs"]
mod results;
#[path = "settings/saving.rs"]
mod saving;
#[path = "settings/security.rs"]
mod security;
pub(crate) use esc_and_search::*;
pub(crate) use keys::*;
pub(crate) use landing::*;
pub(crate) use mcp::*;
pub(crate) use pages::*;
pub(crate) use providers::*;
pub(crate) use results::*;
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
pub(crate) fn backend(cfg: &Config, dir: &Path) -> (SettingsBackend, Arc<Saver>) {
    backend_keeping(cfg, dir, Arc::new(MemoryStore::new()))
}

/// [`backend`] with the keyring `store` the test also holds.
pub(crate) fn backend_keeping(
    cfg: &Config,
    dir: &Path,
    store: Arc<dyn agent::credentials::CredentialStore>,
) -> (SettingsBackend, Arc<Saver>) {
    let mut writer = ConfigWriter::new(dir.join("config.yaml"));
    writer.set_credentials(store);
    let saver = Arc::new(Saver::new(cfg.clone(), cfg.clone(), writer));
    let backend = SettingsBackend {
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
    backend: SettingsBackend,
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
                Test::standing_at(Some(TestVerdict {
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
        assert_eq!(settings.section(), NavSection::Providers);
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
    let (handle, _settings) = open_settings(&mut cx, backend, Show::section(NavSection::Editor));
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
pub(crate) fn with_registry(cfg: &Config, dir: &Path) -> (SettingsBackend, Arc<Saver>) {
    use agent::capabilities_core::Capability;
    let storage = agent::StorageDirs::at(dir);
    let memory = Arc::new(capability_memory::MemoryCapability::in_storage(&storage));
    let mcp = capability_mcp::McpCapability::shared();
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
fn with_sample_registry(cfg: &Config, dir: &Path) -> (SettingsBackend, Arc<Saver>) {
    use agent::capabilities_core::Capability;
    let storage = agent::StorageDirs::at(dir);
    let memory = Arc::new(capability_memory::MemoryCapability::in_storage(&storage));
    let mcp = capability_mcp::McpCapability::shared();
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
) -> (SettingsBackend, Arc<Saver>) {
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

/// Type `query` in the search and take the sheet to the row `section › name`
/// with the keys: `↓` to it, `enter`. Where it goes.
fn go_to(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    settings: &Entity<SettingsSheet>,
    query: &str,
    section: NavSection,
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
        if matches!(show.place, settings::SettingsTarget::Row(_)) {
            assert!(
                settings.read(cx).marked(),
                "`{query}`: the page drew the row it was taken to"
            );
        }
    });
    show
}

/// Press the section `section` in the sheet's list, and draw what it shows.
fn open_section(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, section: NavSection) {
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
