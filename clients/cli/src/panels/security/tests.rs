use crossterm::event::{KeyCode, KeyEvent};

use agent::config::KeyStore;

use super::*;
use crate::panels::sheet::RowKind;

fn registry() -> Arc<Registry> {
    Arc::new(crate::registration::capability_registry(
        capability_memory::register(),
        capability_mcp::register(),
    ))
}

fn sheet(cfg: &Config, mode: Mode) -> SecuritySheet {
    SecuritySheet::new(cfg, registry(), Arc::from([]), mode)
}

fn drive(sheet: &mut SecuritySheet, cfg: &mut Arc<Config>, keys: &[KeyEvent]) -> PanelAction {
    let mut global = Arc::clone(cfg);
    let writer = ConfigWriter::test_sink();
    let mut last = PanelAction::None;
    for key in keys {
        last = sheet.take_key(*key, cfg, &mut global, &writer);
    }
    last
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::from(code)
}

fn focused(sheet: &SecuritySheet) -> String {
    sheet
        .sheet()
        .focused()
        .map(|row| row.id.clone())
        .unwrap_or_default()
}

fn groups(sheet: &SecuritySheet) -> Vec<String> {
    let mut groups: Vec<String> = Vec::new();
    for row in sheet.sheet().rows() {
        let group = row.group.clone().unwrap_or_default();
        if groups.last() != Some(&group) {
            groups.push(group);
        }
    }
    groups
}

/// The five groups of the SDK's page, in its order, each under its heading.
#[test]
fn the_rows_are_the_pages_groups_in_order() {
    let sheet = sheet(&Config::default(), Mode::Auto);
    assert_eq!(
        groups(&sheet),
        [
            "Sandbox",
            "Permission mode",
            "Guards",
            "Protected places",
            "Keys"
        ]
    );
}

/// The mode in force is the chosen row, and choosing another answers with the
/// one action that asks the agent.
#[test]
fn a_mode_row_is_chosen_through_the_one_path_that_asks_the_agent() {
    let mut cfg = Arc::new(Config::default());
    let mut sheet = sheet(&cfg, Mode::Auto);
    let chosen: Vec<&str> = sheet
        .sheet()
        .rows()
        .iter()
        .filter(|row| row.id.starts_with("mode:") && row.kind == RowKind::Choice { chosen: true })
        .map(|row| row.id.as_str())
        .collect();
    assert_eq!(chosen, ["mode:auto"]);
    sheet.sheet_mut().set_focus("mode:bypass");
    let action = drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]);
    assert!(
        matches!(
            action,
            PanelAction::SetPermissionMode { mode: Mode::Bypass }
        ),
        "{action:?}"
    );
}

/// Choosing where keys are kept saves it in the user's own config and says it
/// applies at the next start: no reload, the choice follows in the rows, and
/// what is in force is shown beside it until the next start.
#[test]
fn a_key_store_row_saves_the_choice_and_says_it_applies_at_the_next_start() {
    let mut cfg = Config::default();
    cfg.set_keys_in_force(agent::config::KeysInForce::Keyring);
    let mut cfg = Arc::new(cfg);
    let mut sheet = sheet(&cfg, Mode::Auto);
    let chosen = |sheet: &SecuritySheet| -> Vec<String> {
        sheet
            .sheet()
            .rows()
            .iter()
            .filter(|row| {
                row.id.starts_with("keys:") && row.kind == RowKind::Choice { chosen: true }
            })
            .map(|row| row.id.clone())
            .collect()
    };
    assert_eq!(chosen(&sheet), ["keys:keyring"]);
    assert!(sheet
        .sheet()
        .rows()
        .iter()
        .all(|row| row.id != "fact:keys-in-force"));

    sheet.sheet_mut().set_focus("keys:env");
    let action = drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]);
    let PanelAction::Message(words) = action else {
        panic!("{action:?}");
    };
    assert!(words.contains("next start"), "{words}");
    assert_eq!(cfg.key_store(), KeyStore::Env);
    assert_eq!(chosen(&sheet), ["keys:env"]);
    // Still the keyring in force, until the next start.
    assert!(sheet
        .sheet()
        .rows()
        .iter()
        .any(|row| row.id == "fact:keys-in-force"));

    // Choosing what is saved changes nothing.
    let action = drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]);
    assert!(matches!(action, PanelAction::None), "{action:?}");

    // And back: the default leaves the file.
    sheet.sheet_mut().set_focus("keys:keyring");
    drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]);
    assert_eq!(cfg.key_store, None);
    assert_eq!(chosen(&sheet), ["keys:keyring"]);
}

/// What the page only states is a row the cursor stops on, as it does on
/// `/skills`' folders: the list scrolls to the focused row, so a row the
/// cursor skipped would keep every row after it (the Keys' choices) off the
/// screen. `enter` does nothing on one, and a sentence under a heading (a
/// note) is the one thing skipped.
#[test]
fn facts_are_rows_the_cursor_stops_on_and_notes_are_not() {
    let mut cfg = Arc::new(Config::default());
    let mut sheet = sheet(&cfg, Mode::Auto);
    let facts: Vec<String> = sheet
        .sheet()
        .rows()
        .iter()
        .filter(|row| row.fixed)
        .map(|row| row.id.clone())
        .collect();
    assert!(facts.iter().any(|id| id == "guard:shell"), "{facts:?}");
    assert!(facts.iter().any(|id| id == "fact:keyring"), "{facts:?}");
    let notes: Vec<&str> = sheet
        .sheet()
        .rows()
        .iter()
        .filter(|row| row.inert)
        .map(|row| row.id.as_str())
        .collect();
    assert_eq!(notes.len(), 4, "{notes:?}");
    assert!(notes.iter().all(|id| id.starts_with("note:")), "{notes:?}");

    // Down from the last mode row stops on the first guard, and goes on
    // through every fact to the Keys' choices.
    sheet.sheet_mut().set_focus("mode:bypass");
    drive(&mut sheet, &mut cfg, &[key(KeyCode::Down)]);
    assert_eq!(focused(&sheet), "guard:shell");
    let mut stopped = vec![focused(&sheet)];
    for _ in 0..40 {
        let before = focused(&sheet);
        drive(&mut sheet, &mut cfg, &[key(KeyCode::Down)]);
        if focused(&sheet) == before {
            break;
        }
        stopped.push(focused(&sheet));
    }
    for id in ["guard:denied", "keys:keyring", "keys:env", "fact:keyring"] {
        assert!(
            stopped.iter().any(|stopped| stopped == id),
            "{id}: {stopped:?}"
        );
    }
    assert!(
        stopped.iter().all(|id| !id.starts_with("note:")),
        "{stopped:?}"
    );
    assert_eq!(
        stopped.last().map(String::as_str),
        Some("fact:keyring-service")
    );
}

/// `enter` on a fact edits nothing and answers nothing: no field opens.
#[test]
fn enter_on_a_fact_does_nothing() {
    let mut cfg = Arc::new(Config::default());
    let mut sheet = sheet(&cfg, Mode::Auto);
    for id in ["guard:shell", "fact:keyring"] {
        sheet.sheet_mut().set_focus(id);
        assert_eq!(focused(&sheet), id);
        let action = drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]);
        assert!(matches!(action, PanelAction::None), "{id}: {action:?}");
        // No field was opened: `esc` closes the sheet rather than ending an
        // edit.
        let closed = drive(&mut sheet, &mut cfg, &[key(KeyCode::Esc)]);
        assert!(matches!(closed, PanelAction::Close), "{id}: {closed:?}");
    }
}

#[cfg(all(unix, not(lulu_no_sandbox)))]
mod with_a_sandbox {
    use agent::capabilities_core::sandbox::{
        CAPABILITY, NETWORK, PROCESSES, SANDBOX, SECRETS, WRITABLE,
    };

    use super::*;
    use crate::panels::sheet::Row;

    /// Where the platform has no sandbox the sheet has no sandbox row to open
    /// on, so this is the sandbox platforms' alone.
    #[test]
    fn it_opens_on_the_sandbox_switch() {
        let sheet = sheet(&Config::default(), Mode::Manual);
        assert_eq!(focused(&sheet), "set:io-local/sandbox");
    }

    /// A switch is the io capability's setting: toggled, it is saved in the
    /// config and the agent reloads; the row follows.
    #[test]
    fn a_switch_saves_the_io_setting_and_the_row_follows() {
        let mut cfg = Arc::new(Config::default());
        let mut sheet = sheet(&cfg, Mode::Auto);
        sheet
            .sheet_mut()
            .set_focus(&format!("set:{CAPABILITY}/{NETWORK}"));
        let action = drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]);
        assert!(matches!(action, PanelAction::ReloadConfig), "{action:?}");
        assert_eq!(
            cfg.capability_config_value(CAPABILITY, NETWORK),
            Some(&serde_json::json!(false))
        );
        let row = sheet
            .sheet()
            .rows()
            .iter()
            .find(|row| row.id == format!("set:{CAPABILITY}/{NETWORK}"))
            .unwrap();
        assert_eq!(row.kind, RowKind::Toggle { on: false });
    }

    /// The writable folders are a value row: typed in, saved as the setting.
    #[test]
    fn the_writable_list_saves_through_the_field_editor() {
        let mut cfg = Arc::new(Config::default());
        let mut sheet = sheet(&cfg, Mode::Auto);
        sheet
            .sheet_mut()
            .set_focus(&format!("set:{CAPABILITY}/{WRITABLE}"));
        let mut keys = vec![key(KeyCode::Enter)];
        keys.extend("/tmp".chars().map(|ch| key(KeyCode::Char(ch))));
        keys.push(key(KeyCode::Enter));
        let action = drive(&mut sheet, &mut cfg, &keys);
        assert!(matches!(action, PanelAction::ReloadConfig), "{action:?}");
        assert_eq!(
            cfg.capability_config_value(CAPABILITY, WRITABLE),
            Some(&serde_json::json!("/tmp"))
        );
    }

    fn config_off() -> Config {
        let mut cfg = Config::default();
        agent::commands::sandbox::apply(&mut cfg, SANDBOX, false);
        cfg
    }

    fn row<'a>(sheet: &'a SecuritySheet, id: &str) -> &'a Row {
        sheet
            .sheet()
            .rows()
            .iter()
            .find(|row| row.id == id)
            .unwrap()
    }

    /// With the sandbox off, the settings that need it are dimmed rows and a
    /// sentence closes the group; the switch itself and Hide credentials are
    /// not.
    #[test]
    fn with_the_sandbox_off_its_settings_are_dormant_and_a_line_says_when_they_apply() {
        let sheet = sheet(&config_off(), Mode::Auto);
        for key in [NETWORK, PROCESSES, WRITABLE] {
            assert!(
                row(&sheet, &format!("set:{CAPABILITY}/{key}")).dormant,
                "{key}"
            );
        }
        assert!(!row(&sheet, &format!("set:{CAPABILITY}/{SANDBOX}")).dormant);
        assert!(!row(&sheet, &format!("set:{CAPABILITY}/{SECRETS}")).dormant);
        let footnote = row(&sheet, "footnote:Sandbox");
        assert_eq!(footnote.label, "Applies when Sandbox is on.");
        assert!(footnote.inert);
        assert!(sheet
            .sheet()
            .rows()
            .iter()
            .all(|row| row.group.as_deref() == Some("Sandbox") || !row.dormant));
        // With the sandbox on there is none of it.
        let sheet = super::sheet(&Config::default(), Mode::Auto);
        assert!(sheet.sheet().rows().iter().all(|row| !row.dormant));
        assert!(sheet
            .sheet()
            .rows()
            .iter()
            .all(|row| row.id != "footnote:Sandbox"));
    }

    /// `enter` on a dormant switch changes nothing and says to turn the
    /// sandbox on first; the saved value is kept, and `enter` on the
    /// sandbox's own switch still works and wakes the rows.
    #[test]
    fn a_toggle_while_the_sandbox_is_off_does_nothing_and_says_so() {
        let mut cfg = Arc::new(config_off());
        let mut sheet = sheet(&cfg, Mode::Auto);
        let network = format!("set:{CAPABILITY}/{NETWORK}");
        sheet.sheet_mut().set_focus(&network);
        let action = drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]);
        let PanelAction::Message(words) = action else {
            panic!("{action:?}");
        };
        assert_eq!(words, "Turn Sandbox on first.");
        assert_eq!(cfg.capability_config_value(CAPABILITY, NETWORK), None);
        assert_eq!(row(&sheet, &network).kind, RowKind::Toggle { on: true });

        // The sandbox switch is not dormant: it turns on, and the rows wake.
        sheet
            .sheet_mut()
            .set_focus(&format!("set:{CAPABILITY}/{SANDBOX}"));
        let action = drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]);
        assert!(matches!(action, PanelAction::ReloadConfig), "{action:?}");
        assert!(sheet.sheet().rows().iter().all(|row| !row.dormant));
        sheet.sheet_mut().set_focus(&network);
        let action = drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]);
        assert!(matches!(action, PanelAction::ReloadConfig), "{action:?}");
        assert_eq!(
            cfg.capability_config_value(CAPABILITY, NETWORK),
            Some(&serde_json::json!(false))
        );
    }

    /// The writable list does not open its field while the sandbox is off.
    #[test]
    fn the_writable_field_does_not_open_while_the_sandbox_is_off() {
        let mut cfg = Arc::new(config_off());
        let mut sheet = sheet(&cfg, Mode::Auto);
        sheet
            .sheet_mut()
            .set_focus(&format!("set:{CAPABILITY}/{WRITABLE}"));
        let action = drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]);
        assert!(matches!(action, PanelAction::Message(_)), "{action:?}");
        assert_eq!(cfg.capability_config_value(CAPABILITY, WRITABLE), None);
        // No field is open: `esc` closes the sheet.
        let closed = drive(&mut sheet, &mut cfg, &[key(KeyCode::Esc)]);
        assert!(matches!(closed, PanelAction::Close), "{closed:?}");
    }

    #[test]
    fn the_sandbox_group_lists_the_five_settings() {
        let sheet = sheet(&Config::default(), Mode::Auto);
        let ids: Vec<&str> = sheet
            .sheet()
            .rows()
            .iter()
            .filter(|row| row.group.as_deref() == Some("Sandbox") && !row.inert)
            .map(|row| row.id.as_str())
            .collect();
        assert_eq!(
            ids,
            [
                "set:io-local/sandbox",
                "set:io-local/sandbox_network",
                "set:io-local/sandbox_secrets",
                "set:io-local/sandbox_processes",
                "set:io-local/sandbox_writable",
            ]
        );
    }
}
