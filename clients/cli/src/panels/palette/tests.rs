//! The palette's groups, match and keys (§9.13).

use std::sync::Arc;

use agent::Config;
use crossterm::event::{KeyCode, KeyEvent};

use super::*;
use crate::panels::SettingsContext;

fn command(name: &str, aliases: &[&str]) -> Cmd {
    Cmd {
        name: name.to_string(),
        desc: format!("What /{name} does"),
        usage: String::new(),
        aliases: aliases.iter().map(ToString::to_string).collect(),
        shortcut: None,
        keywords: Vec::new(),
    }
}

/// Four built-in commands and a skill, as `slash::palette` lists them.
fn commands() -> Vec<Cmd> {
    vec![
        command("compact", &[]),
        command("exit", &["quit"]),
        command("mode", &["permissions"]),
        command("model", &[]),
        command("your-skill", &[]),
    ]
}

fn labels(rows: &[Row]) -> Vec<String> {
    rows.iter().map(|row| row.label.clone()).collect()
}

/// The config with a local `OpenAI` endpoint, as the palette mockup's.
fn local_cfg() -> Config {
    let mut cfg = Config {
        model: Some("openai:nemotron".parse().unwrap()),
        ..Config::default()
    };
    cfg.providers
        .entry(agent::ProviderName::openai())
        .or_default()
        .base_url = Some("http://localhost:8000/v1".to_string());
    cfg
}

fn session(id: &str, title: &str, turns: usize) -> SessionMeta {
    SessionMeta {
        id: id.to_string(),
        timestamp: "2026-09-29T10:00:00Z".to_string(),
        model: "openai:nemotron".to_string(),
        cwd: "/work".to_string(),
        turns,
        title: Some(title.to_string()),
        archived: false,
        pinned: None,
    }
}

fn noon() -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339("2026-09-29T12:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc)
}

/// Every group, as `ctrl+k` opens it.
fn everything(cfg: &Config) -> Vec<Entry> {
    let mut entries = command_entries(&commands(), true);
    entries.extend(setting_entries(crate::panels::every_row(
        &SettingsContext::for_test(),
        cfg,
        cfg,
    )));
    entries.extend(session_entries(
        &[session("3fa2c1", "Turns end early", 14)],
        noon(),
    ));
    entries
}

#[test]
fn commands_come_first_then_skills_and_what_starts_with_the_query_leads() {
    let rows = matching(&command_entries(&commands(), true), "mo");
    assert_eq!(labels(&rows), ["/mode", "/model"]);
    assert!(rows
        .iter()
        .all(|row| row.group.as_deref() == Some("Commands")));
    // The typed part is bold: the label's characters after the slash.
    assert_eq!(rows[0].hits, [1, 2]);

    let rows = matching(&command_entries(&commands(), true), "");
    assert_eq!(
        labels(&rows),
        ["/compact", "/exit", "/mode", "/model", "/your-skill"]
    );
    assert_eq!(rows[4].group.as_deref(), Some("Skills"));
}

/// A command is matched by its name, not its slash: `e` starts `/effort`
/// and is only inside `/browser` and `/clear`, so `/effort` leads though
/// it is listed after them, the slash typed or not; a skill's name ranks
/// the same way within its group, and an alias's start never beats a
/// name's.
#[test]
fn a_name_that_starts_with_the_query_leads_its_group() {
    let listed = vec![
        command("browser", &[]),
        command("clear", &["effortless"]),
        command("effort", &[]),
        command("setup", &[]),
        command("ensure", &[]),
    ];
    let entries = command_entries(&listed, true);
    let rows = matching(&entries, "e");
    assert_eq!(
        labels(&rows),
        ["/effort", "/browser", "/clear", "/ensure", "/setup"]
    );
    assert_eq!(rows[3].group.as_deref(), Some("Skills"));
    assert_eq!(rows[0].hits, [1]);
    assert_eq!(labels(&matching(&entries, "/e"))[0], "/effort");
    assert_eq!(
        labels(&matching(&entries, "eff")),
        ["/effort", "/clear · /effortless"]
    );
}

#[test]
fn a_fuzzy_match_finds_letters_apart_after_the_closer_matches() {
    let rows = matching(&command_entries(&commands(), true), "mdl");
    assert_eq!(labels(&rows), ["/model"]);
    assert_eq!(rows[0].hits, [1, 3, 5]);
    let rows = matching(&command_entries(&commands(), true), "od");
    assert_eq!(labels(&rows), ["/mode", "/model"], "inside, in order");
}

/// An alias ranks below every match of a name (§9.13): `/keys` holds `ks`
/// letters apart, yet leads a command whose alias starts with `ks`.
#[test]
fn a_names_letters_apart_lead_an_aliass_start() {
    let listed = vec![command("clear", &["ksclear"]), command("keys", &["help"])];
    let rows = matching(&command_entries(&listed, true), "ks");
    assert_eq!(labels(&rows), ["/keys", "/clear · /ksclear"]);
}

/// A command found by another name shows it, the typed part bold.
#[test]
fn an_alias_match_is_visible_and_highlighted() {
    let rows = matching(&command_entries(&commands(), true), "qui");
    assert_eq!(labels(&rows), ["/exit · /quit"]);
    let bold: String = rows[0]
        .hits
        .iter()
        .map(|at| rows[0].label.chars().nth(*at).unwrap())
        .collect();
    assert_eq!(bold, "qui");
}

/// The row's accept criterion: a settings row is found by its value.
#[test]
fn the_palette_finds_a_settings_row_by_its_value() {
    let cfg = local_cfg();
    let rows = matching(&everything(&cfg), "localhost:8000");
    assert_eq!(labels(&rows), ["Model › Base URL"]);
    assert_eq!(rows[0].group.as_deref(), Some("Settings"));
    assert_eq!(rows[0].value_words(), "http://localhost:8000/v1");
    assert_eq!(rows[0].description, "openai");
}

#[test]
fn every_group_is_listed_in_order() {
    let rows = matching(&everything(&local_cfg()), "");
    let mut groups: Vec<&str> = rows.iter().filter_map(|row| row.group.as_deref()).collect();
    groups.dedup();
    assert_eq!(
        groups,
        ["Commands", "Settings", "Skills", "Recent sessions"]
    );
    let labels = labels(&rows);
    for label in [
        "Permissions › Bypass",
        "Effort › medium",
        "Profile › claude",
        "Model › Temperature",
        "Integrations › MCP servers",
        "Logs › Logging",
    ] {
        assert!(labels.iter().any(|l| l == label), "{label}: {labels:#?}");
    }
    let session = rows.last().unwrap();
    assert_eq!(session.label, "Turns end early");
    assert_eq!(session.description, "2h ago · 14 turns");
}

fn press(palette: &mut PaletteSheet, code: KeyCode) -> PanelAction {
    let mut cfg = Arc::new(Config::default());
    let mut global = Arc::clone(&cfg);
    SheetOwner::handle_key(
        palette,
        KeyEvent::from(code),
        &mut cfg,
        &mut global,
        &ConfigWriter::test_sink(),
    )
}

fn type_text(palette: &mut PaletteSheet, text: &str) {
    for ch in text.chars() {
        assert!(matches!(
            press(palette, KeyCode::Char(ch)),
            PanelAction::None
        ));
    }
}

fn focused(palette: &PaletteSheet) -> String {
    palette
        .sheet()
        .focused()
        .map(|row| row.label.clone())
        .unwrap_or_default()
}

/// Letters narrow the list and the best match takes the focus; `enter`
/// runs a command, `tab` completes it into the input.
#[test]
fn typing_narrows_the_palette_and_enter_runs_the_best_match() {
    let mut palette = PaletteSheet::new(everything(&local_cfg()));
    type_text(&mut palette, "mod");
    assert_eq!(focused(&palette), "/mode");
    let hints = crate::keymap::hint_line(palette.sheet().keymap().bindings(), 200);
    let hints: String = hints
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert_eq!(
        hints,
        "↑↓ move  ·  enter run  ·  tab complete  ·  esc close"
    );
    assert!(matches!(
        press(&mut palette, KeyCode::Down),
        PanelAction::None
    ));
    assert_eq!(focused(&palette), "/model");
    assert!(matches!(
        press(&mut palette, KeyCode::Enter),
        PanelAction::RunSlashCommand(command) if command == "/model"
    ));
    assert!(matches!(
        press(&mut palette, KeyCode::Tab),
        PanelAction::CompleteInput(text) if text == "/model "
    ));
    assert!(matches!(
        press(&mut palette, KeyCode::Esc),
        PanelAction::Close
    ));
}

/// A typed name takes the focus whatever its group: with a skill `pr`,
/// `pr` focuses it though `/profile` is listed first, and `enter` runs
/// it; an alias typed whole focuses its command.
#[test]
fn a_typed_name_takes_the_focus_over_a_command_listed_first() {
    let mut listed = commands();
    listed.push(command("profile", &[]));
    listed.push(command("pr", &[]));
    let mut palette = PaletteSheet::new(command_entries(&listed, true));
    type_text(&mut palette, "pr");
    assert_eq!(labels(palette.sheet().rows())[0], "/profile");
    assert_eq!(focused(&palette), "/pr");
    assert!(matches!(
        press(&mut palette, KeyCode::Enter),
        PanelAction::RunSlashCommand(command) if command == "/pr"
    ));

    let mut palette = PaletteSheet::new(command_entries(&listed, true));
    type_text(&mut palette, "permissions");
    assert_eq!(focused(&palette), "/mode · /permissions");
}

/// A name wider than the sheet's label column is cut with `…`, and its
/// bold hits past the cut go with it; an alias stays whole after its cut
/// name.
#[test]
fn a_long_name_is_cut_to_the_label_column() {
    let long = "a-project-command-with-an-extremely-long-name";
    let listed = vec![command(long, &["alias"])];
    let rows = matching(&command_entries(&listed, true), "name");
    assert_eq!(rows[0].label.chars().count(), MAX_LABEL);
    assert!(rows[0].label.ends_with('…'));
    assert!(rows[0].hits.is_empty(), "`name` is past the cut");
    let rows = matching(&command_entries(&listed, true), "a-pro");
    assert_eq!(rows[0].hits, [1, 2, 3, 4, 5]);
    let rows = matching(&command_entries(&listed, true), "alias");
    assert_eq!(rows[0].label.chars().count(), MAX_LABEL);
    assert!(rows[0].label.ends_with("… · /alias"), "{}", rows[0].label);
}

/// `tab` is offered only where it completes: not over typed text.
#[test]
fn tab_completes_only_when_the_input_is_empty() {
    let mut palette = PaletteSheet::new(command_entries(&commands(), false));
    assert!(!palette
        .sheet()
        .keymap()
        .bindings()
        .iter()
        .any(|binding| binding.action == crate::keymap::Action::Complete));
    assert!(matches!(
        press(&mut palette, KeyCode::Tab),
        PanelAction::None
    ));
}

/// A settings row opens its tab with it focused; a session loads.
#[test]
fn enter_opens_a_setting_on_its_tab_and_loads_a_session() {
    let mut palette = PaletteSheet::new(everything(&local_cfg()));
    type_text(&mut palette, "8000");
    assert_eq!(focused(&palette), "Model › Base URL");
    assert!(matches!(
        press(&mut palette, KeyCode::Enter),
        PanelAction::OpenSettings { tab: SettingsTab::Model, row } if row == "provider:openai/base-url"
    ));

    let mut palette = PaletteSheet::new(everything(&local_cfg()));
    type_text(&mut palette, "early");
    assert_eq!(focused(&palette), "Turns end early");
    let keys = palette.sheet().keymap();
    assert!(keys
        .bindings()
        .iter()
        .any(|binding| binding.action == crate::keymap::Action::Load));
    assert!(matches!(
        press(&mut palette, KeyCode::Enter),
        PanelAction::LoadSession(id) if id == "3fa2c1"
    ));
}

/// A paste reaches the filter without a key; the next refresh matches it.
#[test]
fn a_pasted_query_is_matched_on_refresh() {
    let cfg = local_cfg();
    let mut palette = PaletteSheet::new(everything(&cfg));
    palette.sheet_mut().paste("localhost");
    palette.refresh(&cfg, &cfg);
    assert_eq!(focused(&palette), "Model › Base URL");
    assert_eq!(palette.sheet().rows().len(), 1);
}

/// A row of the Model tab's palette rows opens its sub-screen on it.
#[tokio::test]
async fn a_model_setting_opens_its_sub_screen_focused() {
    let cfg = local_cfg();
    let settings = crate::panels::SettingsSheet::open(
        SettingsContext::for_test(),
        SettingsTab::Model,
        Some("provider:openai/base-url"),
        &cfg,
        &cfg,
    );
    let sheet = settings.sheet();
    assert!(sheet.goes_back());
    assert_eq!(sheet.focused().map(|row| row.id.as_str()), Some("base-url"));

    let settings = crate::panels::SettingsSheet::open(
        SettingsContext::for_test(),
        SettingsTab::Model,
        Some("settings/Temperature"),
        &cfg,
        &cfg,
    );
    assert_eq!(
        settings.sheet().focused().map(|row| row.id.as_str()),
        Some("Temperature")
    );
    assert_eq!(settings.sheet().title(), "nemotron settings");
}

/// A search for a provider's name finds its row on the Providers tab and the
/// rows of its form (the Model tab's `provider:<name>/<row>`).
#[test]
fn the_palette_finds_a_named_provider_on_both_tabs() {
    let mut cfg = Config::default();
    crate::app::with_cloud_providers(&mut cfg);
    cfg.providers.insert(
        agent::ProviderName::new("Groq").unwrap(),
        agent::config::schema::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            base_url: Some("http://127.0.0.1:9/v1".to_string()),
            ..Default::default()
        },
    );
    let entries = setting_entries(crate::panels::every_row(
        &SettingsContext::for_test(),
        &cfg,
        &cfg,
    ));
    let rows = matching(&entries, "groq");
    let found = labels(&rows);
    assert!(found.contains(&"Providers › Groq".to_string()), "{found:?}");
    let model_row = rows
        .iter()
        .find(|row| labels(std::slice::from_ref(*row))[0] == "Model › Name")
        .unwrap_or_else(|| panic!("the Model tab's rows for it: {found:?}"));
    assert_eq!(model_row.description, "Groq");
    // The legacy names are shown as written too.
    let rows = matching(&entries, "anthropic");
    assert!(
        rows.iter().any(|row| row.description == "anthropic"),
        "{:?}",
        labels(&rows)
    );
}

/// Each configured provider is a row of the Providers tab in the palette.
#[test]
fn the_palette_finds_each_configured_provider() {
    let mut cfg = Config::default();
    crate::app::with_cloud_providers(&mut cfg);
    let entries = setting_entries(crate::panels::every_row(
        &SettingsContext::for_test(),
        &cfg,
        &cfg,
    ));
    let rows = matching(&entries, "providers");
    assert!(
        labels(&rows).contains(&"Providers › anthropic".to_string())
            && labels(&rows).contains(&"Providers › openai".to_string())
            && labels(&rows).contains(&"Providers › Add provider".to_string()),
        "{:?}",
        labels(&rows)
    );
}

/// The Settings group finds each web search provider's rows by its name:
/// its row in the Integrations tab's web search section, with its key's
/// state, and its settings. `enter` on a setting opens the provider's
/// settings with it focused.
#[test]
fn the_palette_finds_each_web_search_providers_rows() {
    let cfg = Config::default();
    let context = SettingsContext {
        registry: Arc::new(crate::registration::capability_registry(
            capability_memory::register(),
            capability_mcp::register(),
            capability_browser::register(),
        )),
        ..SettingsContext::for_test()
    };
    let entries = setting_entries(crate::panels::every_row(&context, &cfg, &cfg));
    let rows = matching(&entries, "tavily");
    assert_eq!(
        labels(&rows),
        [
            "Integrations › Tavily",
            "Integrations › Tavily › API key",
            "Integrations › Tavily › Max results per search"
        ]
    );
    assert_eq!(rows[0].value_words(), "not set");
    let rows = matching(&entries, "exa");
    assert_eq!(labels(&rows)[0], "Integrations › Exa");
    let rows = matching(&entries, "duckduckgo");
    assert_eq!(rows[0].value_words(), "in use · no key needed");

    let mut palette = PaletteSheet::new(entries);
    type_text(&mut palette, "tavily");
    press(&mut palette, KeyCode::Down);
    assert_eq!(focused(&palette), "Integrations › Tavily › API key");
    let action = press(&mut palette, KeyCode::Enter);
    let PanelAction::OpenSettings { tab, row } = action else {
        panic!("{action:?}");
    };
    assert_eq!(tab, SettingsTab::Integrations);
    let settings = crate::panels::SettingsSheet::open(context, tab, Some(&row), &cfg, &cfg);
    assert_eq!(settings.sheet().title(), "Tavily");
    assert_eq!(
        settings.sheet().focused().map(|row| row.id.as_str()),
        Some("set:web-search-tavily/api_key")
    );
}
