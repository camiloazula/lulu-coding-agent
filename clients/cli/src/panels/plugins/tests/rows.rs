//! The Plugins sheet's rows, and what enter, trust, ctrl+d, reload and an argument do.

use super::*;

/// Each plugin is a toggle in its state's words, a project one has its
/// trust action, and the hooks, refused entries and parts sit beneath.
#[test]
fn every_plugin_is_a_row_with_its_state_and_its_hooks_beneath() {
    let open = Open::new();
    let ids: Vec<&str> = open
        .panel
        .sheet
        .rows()
        .iter()
        .map(|row| row.id.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "project:redact-paths",
            "project:redact-paths:0",
            "project:redact-paths:1",
            "project:redact-paths:2",
            "project:redact-paths:3",
            "project:redact-paths:4",
            "project:shell-guard",
            "trust:project:shell-guard",
            "project:shell-guard:0",
            "project:shell-guard:1",
            "project:shell-guard:2",
            "project:turn-log",
            "project:turn-log:0",
            "project:turn-log:1",
            "project:turn-log:2",
            "reload",
        ]
    );
    // What it was installed from: these were written by hand.
    assert_eq!(open.row("project:redact-paths:4").label, "  from");
    assert_eq!(
        open.row("project:redact-paths:4").value_words(),
        "not recorded"
    );
    assert_eq!(
        open.row("project:redact-paths").detail,
        "Trusted: loads without asking · .lulu/plugins"
    );
    assert_eq!(
        open.row("project:shell-guard").detail,
        "Asks before it loads · .lulu/plugins"
    );
    assert_eq!(open.row("project:turn-log").detail, "Off · .lulu/plugins");
    assert_eq!(
        open.row("project:redact-paths").kind,
        RowKind::Toggle { on: true }
    );
    assert_eq!(
        open.row("project:turn-log").kind,
        RowKind::Toggle { on: false }
    );
    assert_eq!(open.row("trust:project:shell-guard").label, "Trust");
    // A hook line: its matcher, timeout and the last check.
    assert_eq!(open.row("project:redact-paths:0").label, "  before_tool");
    assert_eq!(
        open.row("project:redact-paths:0").value_words(),
        "bash|write · 500 ms · passed in 4 ms"
    );
    assert!(open
        .row("project:redact-paths:1")
        .value_words()
        .contains("failed: Protocol(IdMismatch)"));
    // A failed check is drawn as a failure; a passed one is not.
    assert!(open.row("project:redact-paths:1").failed);
    assert!(!open.row("project:redact-paths:0").failed);
    assert_eq!(
        open.row("project:turn-log:0").value_words(),
        "async · not checked"
    );
    // A bundled server is one read-only line: its command line.
    assert_eq!(open.row("project:redact-paths:2").label, "  runs");
    assert_eq!(
        open.row("project:redact-paths:2").value_words(),
        "browser · npx -y browser-mcp@1.2.0 --user-data-dir=${PLUGIN_DATA}/profile"
    );
    assert_eq!(
        open.row("project:redact-paths:3").value_words(),
        "1 skill · 1 server"
    );
}

/// `enter` flips a plugin through `ops::run`: the config takes the switch,
/// the sheet reads it again, and the agent is asked to reload with the
/// capability's words (which end with the skills' own).
#[test]
fn enter_turns_a_plugin_off_and_on_in_the_capabilitys_words() {
    let mut open = Open::new();
    open.panel.sheet.set_focus("project:redact-paths");
    let action = open.press(KeyCode::Enter);
    assert!(
        matches!(&action, PanelAction::PluginsRefresh(words)
            if words.starts_with("Plugin redact-paths is off") && words.contains("Reloaded skills: ")),
        "{action:?}"
    );
    assert_eq!(open.cfg.plugins_off().len(), 2);
    assert_eq!(
        open.row("project:redact-paths").kind,
        RowKind::Toggle { on: false }
    );
    assert_eq!(
        open.row("project:redact-paths").detail,
        "Off · .lulu/plugins"
    );

    let action = open.press(KeyCode::Enter);
    assert!(
        matches!(&action, PanelAction::PluginsRefresh(words)
            if words.starts_with("Plugin redact-paths is on")),
        "{action:?}"
    );
    assert_eq!(open.cfg.plugins_off().len(), 1, "turn-log stays off");
}

/// The trust action pins an untrusted project plugin and takes the pin
/// from a trusted one; the switch is apart from it.
#[test]
fn the_trust_action_pins_and_unpins() {
    let mut open = Open::new();
    assert_eq!(open.cfg.plugins_trusted_pins().len(), 2);
    open.panel.sheet.set_focus("trust:project:shell-guard");
    let action = open.press(KeyCode::Enter);
    assert!(
        matches!(&action, PanelAction::PluginsRefresh(words)
            if words.starts_with("Trusted plugin shell-guard")),
        "{action:?}"
    );
    assert_eq!(open.cfg.plugins_trusted_pins().len(), 3);
    assert_eq!(
        open.row("project:shell-guard").detail,
        "Trusted: loads without asking · .lulu/plugins"
    );
    assert!(
        open.panel
            .sheet
            .rows()
            .iter()
            .all(|row| row.id != "trust:project:shell-guard"),
        "a trusted plugin is not asked for trust again"
    );
}

/// `ctrl+d` asks, and a yes removes the plugin's folder and nothing else;
/// a row with nothing to remove offers no `ctrl+d`.
#[test]
fn ctrl_d_removes_a_plugin_folder_after_its_question() {
    let mut open = Open::new();
    let folder = open.workspace.path().join(".lulu/plugins/shell-guard");
    open.panel.sheet.set_focus("project:shell-guard:0");
    assert!(matches!(open.ctrl_d(), PanelAction::None));
    assert!(folder.exists(), "a hook line is not a plugin");

    open.panel.sheet.set_focus("project:shell-guard");
    assert!(matches!(open.ctrl_d(), PanelAction::None));
    assert!(folder.exists(), "asked first");
    let action = open.press(KeyCode::Enter);
    assert!(
        matches!(&action, PanelAction::PluginsRefresh(words) if words.starts_with("Removed plugin shell-guard.")),
        "{action:?}"
    );
    assert!(!folder.exists());
    assert!(open
        .workspace
        .path()
        .join(".lulu/plugins/redact-paths")
        .exists());
    assert!(open
        .panel
        .found
        .iter()
        .all(|entry| entry.name != "shell-guard"));
}

/// Reload looks at the folders again and says how many plugins it found.
#[test]
fn the_reload_row_scans_the_folders_again() {
    let mut open = Open::new();
    open.panel.sheet.set_focus(sheet::RELOAD_ID);
    let action = open.press(KeyCode::Enter);
    assert!(
        matches!(&action, PanelAction::PluginsRefresh(words)
            if words.starts_with("Reloaded plugins: 3 found, 1 on.")),
        "{action:?}"
    );
}

/// `/plugins <text>` opens the sheet with `text` in its filter: a
/// plugin's name keeps its row and the lines beneath it.
#[test]
fn an_argument_filters_the_sheet_to_the_plugin_it_names() {
    let workspace = tempfile::tempdir().unwrap();
    let cfg = three_plugins(workspace.path());
    let dirs: Arc<[PathBuf]> = Arc::from(vec![workspace.path().to_path_buf()]);
    let panel = PluginsSheet::new(&cfg, agent::config::Profile::Off, dirs).filtered("guard");
    assert_eq!(panel.sheet.filter_text(), "guard");
    assert_eq!(
        panel.sheet.focused().map(|row| row.label.as_str()),
        Some("shell-guard")
    );
}

/// A part the loader turned off says why beneath its plugin: an
/// `egress_proxy` that guards none of its servers turns its MCP off, and
/// the note line, drawn as a failure, is the reason the server line is
/// gone.
#[test]
fn a_part_the_loader_turned_off_says_why_beneath_its_plugin() {
    let workspace = tempfile::tempdir().unwrap();
    let cfg = three_plugins(workspace.path());
    std::fs::write(
        workspace
            .path()
            .join(".lulu/plugins/redact-paths/dev.lulu/hooks.json"),
        r#"{"protocol":1,"hooks":{},"egress_proxy":{"server":"missing"}}"#,
    )
    .unwrap();
    let dirs: Arc<[PathBuf]> = Arc::from(vec![workspace.path().to_path_buf()]);
    let panel = PluginsSheet::new(&cfg, agent::config::Profile::Off, dirs);
    let beneath: Vec<&Row> = panel
        .sheet
        .rows()
        .iter()
        .filter(|row| row.id.starts_with("project:redact-paths:"))
        .collect();
    assert!(
        beneath.iter().all(|row| row.label != "  runs"),
        "no server line"
    );
    let note = beneath
        .iter()
        .find(|row| row.label == "  note")
        .expect("a note line");
    assert!(
        note.value_words().contains("MCP is off"),
        "{}",
        note.value_words()
    );
    assert!(note.failed, "drawn as a failure");
}
