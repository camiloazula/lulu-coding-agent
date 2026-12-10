use agent::capabilities_core::sandbox::{CAPABILITY, NETWORK, SANDBOX, WRITABLE};
use crossterm::event::{KeyCode, KeyEvent};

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
        last = sheet.handle_key(*key, cfg, &mut global, &writer);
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
        .filter(|row| row.kind == RowKind::Choice { chosen: true })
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

/// What the page only states is never focused: the cursor goes from the last
/// row it acts on to the first it acts on, past every guard, folder and key.
#[test]
fn facts_are_skipped_by_the_cursor() {
    let mut cfg = Arc::new(Config::default());
    let mut sheet = sheet(&cfg, Mode::Auto);
    let facts: Vec<String> = sheet
        .sheet()
        .rows()
        .iter()
        .filter(|row| row.inert)
        .map(|row| row.id.clone())
        .collect();
    assert!(facts.iter().any(|id| id == "guard:shell"), "{facts:?}");
    assert!(facts.iter().any(|id| id == "fact:keyring"), "{facts:?}");
    // Down from the last mode row lands nowhere new: nothing after it acts.
    sheet.sheet_mut().set_focus("mode:bypass");
    drive(&mut sheet, &mut cfg, &[key(KeyCode::Down)]);
    assert_eq!(focused(&sheet), "mode:bypass");
    for _ in 0..30 {
        drive(&mut sheet, &mut cfg, &[key(KeyCode::Up)]);
        assert!(!facts.contains(&focused(&sheet)), "{}", focused(&sheet));
    }
    assert_eq!(focused(&sheet), format!("set:{CAPABILITY}/{SANDBOX}"));
}

#[test]
fn it_opens_on_the_sandbox_switch() {
    let sheet = sheet(&Config::default(), Mode::Manual);
    assert_eq!(focused(&sheet), "set:io-local/sandbox");
}

#[cfg(all(unix, not(lulu_no_sandbox)))]
mod with_a_sandbox {
    use super::*;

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
