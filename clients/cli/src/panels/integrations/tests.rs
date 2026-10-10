use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::*;
use crate::panels::sheet::RowKind;

fn registry() -> Arc<Registry> {
    Arc::new(crate::registration::capability_registry(
        capability_memory::register(),
        capability_mcp::register(),
        capability_browser::register(),
    ))
}

fn page(cfg: &Config) -> IntegrationsSheet {
    IntegrationsSheet::new(
        capability_mcp::register(),
        capability_browser::register(),
        registry(),
        cfg,
        cfg,
    )
}

/// `code` pressed on the page, as the settings sheet hands keys over.
fn press(page: &mut IntegrationsSheet, cfg: &mut Arc<Config>, code: KeyCode) -> PanelAction {
    press_key(page, cfg, KeyEvent::from(code))
}

fn press_key(page: &mut IntegrationsSheet, cfg: &mut Arc<Config>, key: KeyEvent) -> PanelAction {
    let mut global = Arc::clone(cfg);
    let writer = ConfigWriter::test_sink();
    SheetOwner::handle_key(page, key, cfg, &mut global, &writer)
}

fn ctrl_e() -> KeyEvent {
    KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL)
}

/// The provider rows by id.
const DDG: &str = "web-search-ddg";
const EXA: &str = "web-search-exa";
const TAVILY: &str = "web-search-tavily";
const LANGSEARCH: &str = "web-search-langsearch";

fn kind_of(page: &IntegrationsSheet, id: &str) -> RowKind {
    page.sheet()
        .rows()
        .iter()
        .find(|row| row.id == id)
        .map_or_else(
            || panic!("no {id}: {:#?}", page.sheet().rows()),
            |row| row.kind.clone(),
        )
}

fn ids(page: &IntegrationsSheet) -> Vec<String> {
    page.sheet()
        .rows()
        .iter()
        .map(|row| row.id.clone())
        .collect()
}

/// One link per integration (§10's `/mcp`, `/browser`), then the web
/// search section (`/websearch`): one choose-one row per provider the
/// registry holds, the one in use chosen, each key's state on the right.
#[test]
fn the_page_links_every_integration_and_lists_the_providers() {
    let cfg = Config::default();
    let page = page(&cfg);
    assert_eq!(ids(&page), [MCP, BROWSER, DDG, EXA, TAVILY, LANGSEARCH]);
    let rows = page.sheet().rows();
    assert_eq!(
        rows[0].kind,
        RowKind::Link {
            value: "none".to_string()
        }
    );
    assert_eq!(
        rows[1].kind,
        RowKind::Link {
            value: "not running".to_string()
        }
    );
    assert!(rows[2..]
        .iter()
        .all(|row| row.group.as_deref() == Some("Web search") && row.edits_details));
    assert_eq!(rows[2].label, "DuckDuckGo");
    assert_eq!(
        rows[2].kind,
        RowKind::Choice { chosen: true },
        "the default"
    );
    assert_eq!(rows[2].aside, "no key needed");
    assert_eq!(rows[3].kind, RowKind::Choice { chosen: false });
    assert_eq!(rows[3].aside, "not set");
    assert_eq!(rows[2].value_words(), "in use · no key needed");
    // A registry without the providers lists none of them.
    let bare = IntegrationsSheet::new(
        capability_mcp::register(),
        capability_browser::register(),
        Arc::default(),
        &cfg,
        &cfg,
    );
    assert_eq!(ids(&bare), [MCP, BROWSER]);
}

/// The providers come from the registry's members of the slot: one it
/// gains is a row with no change to the page.
#[test]
fn a_provider_the_registry_gains_is_a_row() {
    struct Brave;
    impl agent::capabilities_core::Capability for Brave {
        fn name(&self) -> &'static str {
            "web-search-brave"
        }
        fn kind(&self) -> agent::capabilities_core::CapabilityKind {
            agent::capabilities_core::CapabilityKind::Slot(WEB_SEARCH)
        }
    }
    let registry = registry();
    registry.register(|_| Arc::new(Brave));
    let cfg = Config::default();
    let page = IntegrationsSheet::new(
        capability_mcp::register(),
        capability_browser::register(),
        registry,
        &cfg,
        &cfg,
    );
    let brave = page
        .sheet()
        .rows()
        .iter()
        .find(|row| row.id == "web-search-brave")
        .cloned()
        .expect("the new provider is listed");
    assert_eq!(brave.group.as_deref(), Some("Web search"));
    assert_eq!(brave.aside, "no key needed");
    assert!(!brave.edits_details, "nothing to edit");
}

/// `enter` opens an integration's sheet as a sub-screen of the page; `esc`
/// goes back one level: from a server's form to the server list, then to
/// the page, never closing the sheet.
#[test]
fn an_integration_opens_as_a_sub_screen_and_esc_comes_back() {
    let mut cfg = Arc::new(Config::default());
    let mut page = page(&cfg);

    press(&mut page, &mut cfg, KeyCode::Enter);
    assert!(page.edits_mcp());
    assert_eq!(page.sheet().title(), "MCP servers");
    assert!(page.sheet().goes_back(), "the server list goes back");
    // Add a stdio server: its form opens over the list.
    page.sheet_mut().set_focus("add-stdio");
    let action = press(&mut page, &mut cfg, KeyCode::Enter);
    assert!(matches!(action, PanelAction::McpReloadWithMessage(_)));
    assert!(page.sheet().title().starts_with("MCP server "));
    let action = press(&mut page, &mut cfg, KeyCode::Esc);
    assert!(matches!(action, PanelAction::None));
    assert_eq!(page.sheet().title(), "MCP servers", "back to the list");
    assert_eq!(
        page.sheet().rows()[0].id,
        "server:stdio-server",
        "the list follows the config"
    );
    press(&mut page, &mut cfg, KeyCode::Esc);
    assert!(!page.edits_mcp());
    assert_eq!(page.sheet().title(), "Integrations", "back to the page");
    assert_eq!(
        page.sheet().rows()[0].kind,
        RowKind::Link {
            value: "1 server".to_string()
        }
    );

    page.sheet_mut().set_focus(BROWSER);
    press(&mut page, &mut cfg, KeyCode::Enter);
    assert_eq!(page.sheet().title(), "Browser");
    press(&mut page, &mut cfg, KeyCode::Esc);
    assert_eq!(page.sheet().title(), "Integrations");
    let action = press(&mut page, &mut cfg, KeyCode::Esc);
    assert!(
        matches!(action, PanelAction::Close),
        "the page's esc closes"
    );
}

/// `enter` on a form's toggle (§9.12) turns it on or off and saves it, in
/// place: the browser's headless switch, an MCP server's trusted flag.
/// `space` toggles nothing; it is filter text.
#[test]
fn enter_toggles_a_forms_switch_and_space_does_not() {
    let mut cfg = Arc::new(Config::default());
    let mut page = page(&cfg);
    page.sheet_mut().set_focus(BROWSER);
    press(&mut page, &mut cfg, KeyCode::Enter);
    assert_eq!(page.sheet().title(), "Browser");
    page.sheet_mut().set_focus("headless");
    assert_eq!(kind_of(&page, "headless"), RowKind::Toggle { on: true });

    press(&mut page, &mut cfg, KeyCode::Enter);
    assert_eq!(
        cfg.capability_config_str("browser", "headless", "true"),
        "false",
        "saved"
    );
    assert_eq!(kind_of(&page, "headless"), RowKind::Toggle { on: false });
    assert_eq!(page.sheet().title(), "Browser", "the form stays");
    assert_eq!(
        page.sheet().focused().map(|row| row.id.as_str()),
        Some("headless"),
        "the focus stays"
    );

    press(&mut page, &mut cfg, KeyCode::Char(' '));
    assert_eq!(page.sheet().filter_text(), " ");
    assert_eq!(
        cfg.capability_config_str("browser", "headless", "true"),
        "false",
        "space toggles nothing"
    );
    press(&mut page, &mut cfg, KeyCode::Backspace);
    press(&mut page, &mut cfg, KeyCode::Enter);
    assert_eq!(
        cfg.capability_config_str("browser", "headless", "true"),
        "true"
    );
    press(&mut page, &mut cfg, KeyCode::Esc);

    page.sheet_mut().set_focus(MCP);
    press(&mut page, &mut cfg, KeyCode::Enter);
    page.sheet_mut().set_focus("add-stdio");
    press(&mut page, &mut cfg, KeyCode::Enter);
    page.sheet_mut().set_focus("trusted");
    assert_eq!(kind_of(&page, "trusted"), RowKind::Toggle { on: false });
    let action = press(&mut page, &mut cfg, KeyCode::Enter);
    assert!(matches!(action, PanelAction::McpReloadWithMessage(_)));
    assert_eq!(kind_of(&page, "trusted"), RowKind::Toggle { on: true });
    assert!(page.sheet().title().starts_with("MCP server "), "stays");
}

/// `enter` on a provider chooses it: saved as the slot's pick, the page
/// shows it chosen, and the agent reloads from the next turn. `/websearch`
/// then opens on it.
#[test]
fn enter_chooses_the_provider_and_saves_it() {
    let mut cfg = Arc::new(Config::default());
    let mut page = page(&cfg);
    page.sheet_mut().set_focus(EXA);
    let keys = page.sheet().keymap();
    assert!(keys.binding(crate::keymap::Action::Choose).is_some());
    assert!(keys.binding(crate::keymap::Action::EditProvider).is_some());
    let action = press(&mut page, &mut cfg, KeyCode::Enter);
    assert!(matches!(action, PanelAction::ReloadConfig));
    assert_eq!(
        cfg.capability_slots().get(WEB_SEARCH).map(String::as_str),
        Some(EXA)
    );
    assert_eq!(kind_of(&page, EXA), RowKind::Choice { chosen: true });
    assert_eq!(kind_of(&page, DDG), RowKind::Choice { chosen: false });
    assert_eq!(page.sheet().title(), "Integrations", "the page stays");

    let mut again = self::page(&cfg);
    again.focus(WEB_SEARCH, &cfg);
    assert_eq!(
        again.sheet().focused().map(|row| row.id.as_str()),
        Some(EXA)
    );
}

/// While web search is off, `enter` chooses the provider it uses when it
/// is turned on, and leaves it off; turned on, that provider holds it.
#[test]
fn choosing_while_off_keeps_web_search_off() {
    let mut off = Config::default();
    for id in [DDG, EXA, TAVILY, LANGSEARCH] {
        off.capabilities.entry(id.into()).or_default().enabled = false;
    }
    let mut cfg = Arc::new(off);
    let mut page = page(&cfg);
    page.sheet_mut().set_focus(TAVILY);
    assert!(page
        .sheet()
        .focused()
        .is_some_and(|row| row.detail.contains("Capabilities tab")));
    press(&mut page, &mut cfg, KeyCode::Enter);
    assert!(!cfg.capability_enabled(TAVILY), "still off");
    assert_eq!(kind_of(&page, TAVILY), RowKind::Choice { chosen: true });

    let mut on = (*cfg).clone();
    for id in [DDG, EXA, TAVILY, LANGSEARCH] {
        on.capabilities.entry(id.into()).or_default().enabled = true;
    }
    let (members, is_on) = slot_members(&on, &registry(), WEB_SEARCH);
    assert!(is_on);
    assert!(members
        .iter()
        .any(|member| member.id == TAVILY && member.chosen));
}

/// `ctrl+e` on a provider opens its settings (the key, the result limit)
/// on the first; a key saved there shows on the page; `esc` comes back
/// to the page with the provider still focused.
#[test]
fn ctrl_e_opens_a_providers_settings_and_esc_comes_back() {
    let mut cfg = Arc::new(Config::default());
    let mut page = page(&cfg);
    page.sheet_mut().set_focus(TAVILY);
    press_key(&mut page, &mut cfg, ctrl_e());
    assert_eq!(page.sheet().title(), "Tavily");
    assert!(page.sheet().goes_back());
    assert_eq!(
        page.sheet().focused().map(|row| row.id.as_str()),
        Some("set:web-search-tavily/api_key")
    );
    press(&mut page, &mut cfg, KeyCode::Enter);
    for ch in "tvly-key".chars() {
        press(&mut page, &mut cfg, KeyCode::Char(ch));
    }
    let action = press(&mut page, &mut cfg, KeyCode::Enter);
    assert!(matches!(action, PanelAction::ReloadConfig));
    assert_eq!(
        cfg.capability_config_value(TAVILY, "api_key"),
        Some(&serde_json::json!("tvly-key"))
    );
    let action = press(&mut page, &mut cfg, KeyCode::Esc);
    assert!(matches!(action, PanelAction::None));
    assert_eq!(page.sheet().title(), "Integrations");
    assert_eq!(
        page.sheet().focused().map(|row| row.id.as_str()),
        Some(TAVILY)
    );
    let tavily = page.sheet().rows().iter().find(|row| row.id == TAVILY);
    assert_eq!(tavily.map(|row| row.aside.as_str()), Some("••••••••  set"));

    // Nothing to edit on the other integrations: `ctrl+e` is not offered.
    page.sheet_mut().set_focus(BROWSER);
    assert!(page
        .sheet()
        .keymap()
        .binding(crate::keymap::Action::EditProvider)
        .is_none());
    press_key(&mut page, &mut cfg, ctrl_e());
    assert_eq!(page.sheet().title(), "Integrations");
}

/// A provider's setting named by the palette opens its settings on it.
#[test]
fn a_providers_setting_opens_its_settings_focused() {
    let cfg = Config::default();
    let mut page = page(&cfg);
    let rows = page.palette_rows(&cfg);
    let labels: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
    assert!(labels.contains(&"Tavily"), "{labels:?}");
    assert!(labels.contains(&"Tavily › API key"), "{labels:?}");
    page.focus("set:web-search-exa/max_results", &cfg);
    assert_eq!(page.sheet().title(), "Exa");
    assert_eq!(
        page.sheet().focused().map(|row| row.id.as_str()),
        Some("set:web-search-exa/max_results")
    );
}
