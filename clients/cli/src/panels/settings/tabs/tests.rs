use crossterm::event::{KeyCode, KeyEvent};

use super::*;
use crate::panels::sheet::RowKind;

fn press(settings: &mut SettingsSheet, cfg: &mut Arc<Config>, key: KeyEvent) -> PanelAction {
    let mut global = Arc::clone(cfg);
    let writer = ConfigWriter::test_sink();
    SheetOwner::take_key(settings, key, cfg, &mut global, &writer)
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::from(code)
}

fn open(tab: SettingsTab, focus: Option<&str>) -> SettingsSheet {
    let cfg = Config::default();
    SettingsSheet::open(SettingsContext::for_test(), tab, focus, &cfg, &cfg)
}

/// The settings tabs, in order, with their names.
#[test]
fn the_tabs_keep_their_names_and_order() {
    let names: Vec<&str> = SettingsTab::ALL.iter().map(|tab| tab.name()).collect();
    assert_eq!(
        names,
        [
            "Model",
            "Providers",
            "Permissions",
            "Security",
            "Effort",
            "Profile",
            "Capabilities",
            "Integrations",
            "Logs"
        ]
    );
    assert_eq!(SettingsTab::default(), SettingsTab::Model);
    for (at, tab) in SettingsTab::ALL.iter().enumerate() {
        assert_eq!(tab.index(), at);
    }
}

/// A page's list takes the title `Settings` and the tabs, the page's own
/// tab active; its rows are the page's.
#[test]
fn a_page_sits_under_the_title_and_the_tabs() {
    let settings = open(SettingsTab::Permissions, None);
    let sheet = settings.sheet();
    assert_eq!(sheet.title(), "Settings");
    assert!(sheet.trail().is_empty());
    let (tabs, active) = sheet.tabs();
    assert_eq!(tabs.len(), 9);
    assert_eq!(tabs[active], "Permissions");
    assert_eq!(
        sheet.focused().map(|row| row.id.as_str()),
        Some("manual"),
        "the mode in use"
    );
    assert_eq!(settings.tab(), SettingsTab::Permissions);
}

/// `←` `→` open the next page, from a page's list and from a sub-screen;
/// no tab before the first or after the last.
#[test]
fn the_arrows_switch_the_tab() {
    let mut cfg = Arc::new(Config::default());
    let mut settings = open(SettingsTab::Permissions, None);
    press(&mut settings, &mut cfg, key(KeyCode::Right));
    assert_eq!(settings.tab(), SettingsTab::Security);
    assert_eq!(settings.sheet().tabs().1, 3);
    assert_eq!(settings.sheet().title(), "Settings");
    press(&mut settings, &mut cfg, key(KeyCode::Right));
    assert_eq!(settings.tab(), SettingsTab::Effort);
    press(&mut settings, &mut cfg, key(KeyCode::Right));
    assert_eq!(settings.tab(), SettingsTab::Profile);
    press(&mut settings, &mut cfg, key(KeyCode::Left));
    press(&mut settings, &mut cfg, key(KeyCode::Left));
    press(&mut settings, &mut cfg, key(KeyCode::Left));
    assert_eq!(settings.tab(), SettingsTab::Permissions);

    let mut settings = open(SettingsTab::Logs, None);
    press(&mut settings, &mut cfg, key(KeyCode::Right));
    assert_eq!(settings.tab(), SettingsTab::Logs, "Logs is the last");

    // From a sub-screen of Integrations: the MCP servers.
    let mut settings = open(SettingsTab::Integrations, Some("mcp"));
    press(&mut settings, &mut cfg, key(KeyCode::Enter));
    assert!(settings.sheet().goes_back());
    press(&mut settings, &mut cfg, key(KeyCode::Right));
    assert_eq!(settings.tab(), SettingsTab::Logs);
    assert_eq!(settings.sheet().title(), "Settings");
}

/// A sub-screen keeps its own title behind the trail `Settings › <tab>`
/// (the form mockup); `esc` goes back to the page, then closes the sheet.
#[test]
fn a_sub_screen_has_the_trail_and_esc_goes_back_then_closes() {
    let mut cfg = Arc::new(Config::default());
    let mut settings = open(SettingsTab::Integrations, Some("mcp"));
    assert_eq!(
        settings.sheet().focused().map(|row| row.id.as_str()),
        Some("mcp")
    );
    press(&mut settings, &mut cfg, key(KeyCode::Enter));
    assert!(settings.edits_mcp());
    assert_eq!(settings.sheet().title(), "MCP servers");
    assert_eq!(settings.sheet().trail(), ["Settings", "Integrations"]);
    assert_eq!(
        settings.sheet().tabs().0[settings.sheet().tabs().1],
        "Integrations"
    );

    let action = press(&mut settings, &mut cfg, key(KeyCode::Esc));
    assert!(matches!(action, PanelAction::None));
    assert_eq!(settings.sheet().title(), "Settings");
    assert!(!settings.edits_mcp());
    let action = press(&mut settings, &mut cfg, key(KeyCode::Esc));
    assert!(matches!(action, PanelAction::Close));
}

/// The pages answer their keys as they do alone: a mode chosen on the
/// Permissions tab, a toggle on the Logs tab (saved at once), and a
/// capability's link opening its sub-screen.
#[test]
fn every_page_answers_its_own_keys() {
    let mut cfg = Arc::new(Config::default());
    let mut settings = open(SettingsTab::Permissions, None);
    // The tab opens on the mode in use (`manual` in the test context).
    press(&mut settings, &mut cfg, key(KeyCode::Down));
    let action = press(&mut settings, &mut cfg, key(KeyCode::Enter));
    assert!(matches!(
        action,
        PanelAction::SetPermissionMode { mode: Mode::Auto }
    ));

    let mut settings = open(
        SettingsTab::Logs,
        Some(agent::settings_fields::logs::TELEMETRY_ENABLED.id),
    );
    let was = cfg.telemetry.enabled();
    press(&mut settings, &mut cfg, key(KeyCode::Enter));
    assert_eq!(cfg.telemetry.enabled(), !was);
    assert_eq!(
        settings.sheet().focused().map(|row| row.kind.clone()),
        Some(RowKind::Toggle { on: !was })
    );

    let mut settings = open(SettingsTab::Effort, None);
    assert_eq!(
        settings.sheet().focused().map(|row| row.id.as_str()),
        Some("medium")
    );
    let action = press(&mut settings, &mut cfg, key(KeyCode::Enter));
    assert!(matches!(
        action,
        PanelAction::SetEffort { level } if level == "medium"
    ));
}

/// Without a model the Effort tab has no levels, and says why.
#[test]
fn the_effort_tab_without_a_model_says_why() {
    let cfg = Config::default();
    let context = SettingsContext {
        effort_levels: Vec::new(),
        ..SettingsContext::for_test()
    };
    let settings = SettingsSheet::open(context, SettingsTab::Effort, None, &cfg, &cfg);
    assert!(settings.sheet().rows().is_empty());
    assert_eq!(
        settings.sheet().empty(),
        ("no model yet: choose one on the Model tab", false)
    );
}
