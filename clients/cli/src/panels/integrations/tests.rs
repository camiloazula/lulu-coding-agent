use crossterm::event::{KeyCode, KeyEvent};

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
    let mut global = Arc::clone(cfg);
    let writer = ConfigWriter::test_sink();
    SheetOwner::handle_key(page, KeyEvent::from(code), cfg, &mut global, &writer)
}

fn ids(page: &IntegrationsSheet) -> Vec<String> {
    page.sheet()
        .rows()
        .iter()
        .map(|row| row.id.clone())
        .collect()
}

/// One link per integration (§10's `/mcp`, `/browser`, `/ddg`, `/exa`,
/// `/tavily`), the backends under `Web search`, the one in use saying so.
#[test]
fn the_page_links_every_integration() {
    let cfg = Config::default();
    let page = page(&cfg);
    assert_eq!(ids(&page), [MCP, BROWSER, DDG, EXA, TAVILY]);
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
        .all(|row| row.group.as_deref() == Some("Web search")));
    assert_eq!(rows[2].label, "DuckDuckGo");
    assert_eq!(
        rows[2].kind,
        RowKind::Link {
            value: "in use".to_string()
        },
        "the default backend"
    );
    assert_eq!(
        rows[3].kind,
        RowKind::Link {
            value: String::new()
        }
    );
    // A registry without the backends lists none of them.
    let bare = IntegrationsSheet::new(
        capability_mcp::register(),
        capability_browser::register(),
        Arc::default(),
        &cfg,
        &cfg,
    );
    assert_eq!(ids(&bare), [MCP, BROWSER]);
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

/// A backend's row opens the web-search sub-screen on its first setting,
/// as `/exa` did; `esc` there comes straight back to the page.
#[test]
fn a_backend_opens_its_settings_and_esc_comes_back_to_the_page() {
    let mut cfg = Arc::new(Config::default());
    let mut page = page(&cfg);
    page.sheet_mut().set_focus(EXA);
    press(&mut page, &mut cfg, KeyCode::Enter);
    assert_eq!(page.sheet().title(), "Web search");
    assert_eq!(
        page.sheet().focused().map(|row| row.id.as_str()),
        Some("set:web-search-exa/api_key")
    );
    // A choice there is the capabilities page's: it uses Exa.
    page.sheet_mut().set_focus("cap:web-search-exa");
    let action = press(&mut page, &mut cfg, KeyCode::Enter);
    assert!(matches!(action, PanelAction::ReloadConfig));
    press(&mut page, &mut cfg, KeyCode::Esc);
    assert_eq!(page.sheet().title(), "Integrations");
    let exa = page
        .sheet()
        .rows()
        .iter()
        .find(|row| row.id == EXA)
        .map(|row| row.kind.clone());
    assert_eq!(
        exa,
        Some(RowKind::Link {
            value: "in use".to_string()
        })
    );
}
