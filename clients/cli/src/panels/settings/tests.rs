//! The four settings sheets answer their keys as the typed commands do
//! (§6): `enter` uses the focused option for the session, `ctrl+s` also
//! saves it, letters filter, and a bare letter is never an action.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::*;
use crate::panels::sheet::RowKind;

/// What the owner makes of `keys` pressed in turn: the last answer.
fn drive(owner: &mut impl SheetOwner, cfg: &mut Arc<Config>, keys: &[KeyEvent]) -> PanelAction {
    let mut global = Arc::clone(cfg);
    let writer = ConfigWriter::test_sink();
    let mut last = PanelAction::None;
    for key in keys {
        let event = owner.sheet_mut().handle_key(*key);
        last = owner.answer(event, cfg, &mut global, &writer);
    }
    last
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::from(code)
}

fn ctrl_s() -> KeyEvent {
    KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL)
}

fn letters(text: &str) -> Vec<KeyEvent> {
    text.chars().map(|ch| key(KeyCode::Char(ch))).collect()
}

fn chosen(sheet: &Sheet) -> Vec<String> {
    sheet
        .rows()
        .iter()
        .filter(|row| row.kind == RowKind::Choice { chosen: true })
        .map(|row| row.id.clone())
        .collect()
}

#[test]
fn the_permissions_sheet_uses_or_saves_the_focused_mode() {
    let mut cfg = Arc::new(Config::default());
    let mut sheet = PermissionsSheet::new(Mode::Auto);
    assert_eq!(chosen(sheet.sheet()), ["auto"]);
    assert_eq!(
        sheet.sheet().focused().map(|row| row.id.as_str()),
        Some("auto")
    );
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]),
        PanelAction::SetPermissionMode {
            mode: Mode::Auto,
            save: false
        }
    ));
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &[key(KeyCode::Down), ctrl_s()]),
        PanelAction::SetPermissionMode {
            mode: Mode::Bypass,
            save: true
        }
    ));
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &[key(KeyCode::Esc)]),
        PanelAction::Close
    ));
}

/// The old bare `s` no longer saves: it narrows the list, and `enter` then
/// uses what the filter left.
#[test]
fn a_bare_letter_filters_the_permissions_sheet() {
    let mut cfg = Arc::new(Config::default());
    let mut sheet = PermissionsSheet::new(Mode::Default);
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &letters("s")),
        PanelAction::None
    ));
    let mut keys = vec![key(KeyCode::Backspace)];
    keys.extend(letters("yp"));
    keys.push(key(KeyCode::Enter));
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &keys),
        PanelAction::SetPermissionMode {
            mode: Mode::Bypass,
            save: false
        }
    ));
}

/// The sheet shows each provider's OWN effort values (no `off`: thinking off
/// is its own setting):
/// `OpenAI`'s `none`/`xhigh` and Anthropic's `max` are not interchangeable.
#[test]
fn the_effort_sheet_shows_each_providers_own_levels() {
    let openai = agent::providers::effort_level_names(agent::BackendProtocol::OpenAi);
    assert!(!openai.contains(&"off"), "`off` is not a level");
    assert!(openai.contains(&"none"), "openai exposes its own `none`");
    assert!(openai.contains(&"xhigh"), "openai exposes `xhigh`");
    assert!(!openai.contains(&"max"), "`max` is Anthropic-only");

    let anthropic = agent::providers::effort_level_names(agent::BackendProtocol::Anthropic);
    assert!(!anthropic.contains(&"off"), "`off` is not a level");
    assert!(anthropic.contains(&"max"), "anthropic exposes `max`");
    assert!(!anthropic.contains(&"none"), "`none` is OpenAI-only");

    let sheet = EffortSheet::new(&anthropic, "max");
    let ids: Vec<&str> = sheet
        .sheet()
        .rows()
        .iter()
        .map(|row| row.id.as_str())
        .collect();
    assert_eq!(ids, anthropic);
    assert_eq!(chosen(sheet.sheet()), ["max"]);
}

#[test]
fn the_effort_sheet_uses_or_saves_the_focused_level() {
    let mut cfg = Arc::new(Config::default());
    let mut sheet = EffortSheet::new(&["off", "low", "high"], "low");
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &[key(KeyCode::Down), key(KeyCode::Enter)]),
        PanelAction::SetThinking { level, save: false } if level == "high"
    ));
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &[key(KeyCode::Up), key(KeyCode::Up), ctrl_s()]),
        PanelAction::SetThinking { level, save: true } if level == "off"
    ));
}

#[test]
fn the_profile_sheet_uses_or_saves_the_focused_profile() {
    let mut cfg = Arc::new(Config::default());
    let mut sheet = ProfileSheet::new(Profile::Agents);
    let claude = sheet
        .sheet()
        .rows()
        .iter()
        .find(|row| row.id == "claude")
        .cloned()
        .unwrap();
    assert!(claude.detail.contains("CLAUDE.md"), "{claude:?}");
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &[key(KeyCode::Down), ctrl_s()]),
        PanelAction::SetProfile {
            profile: Profile::Claude,
            save: true
        }
    ));
    let mut keys = letters("agen");
    keys.push(key(KeyCode::Enter));
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &keys),
        PanelAction::SetProfile {
            profile: Profile::Agents,
            save: false
        }
    ));
}

/// The logs are saved at once: enter turns logging on or off, enter picks
/// the level, and the rows follow the new config (no `ctrl+s`: nothing
/// here is session-only).
#[test]
fn the_logs_sheet_saves_the_switch_and_the_level() {
    let mut cfg = Arc::new(Config::default());
    let was_on = cfg.logger.enabled();
    let mut sheet = LogsSheet::new(&cfg);
    assert_eq!(
        sheet.sheet().focused().map(|row| row.id.as_str()),
        Some(LOGGING)
    );
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]),
        PanelAction::None
    ));
    assert_eq!(cfg.logger.enabled(), !was_on);
    assert_eq!(
        sheet.sheet().rows()[0].kind,
        RowKind::Toggle { on: !was_on }
    );

    let mut keys = letters("deb");
    keys.push(key(KeyCode::Enter));
    drive(&mut sheet, &mut cfg, &keys);
    assert_eq!(cfg.logger.level(), "debug");
    assert_eq!(chosen(sheet.sheet()), ["debug"]);
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &[ctrl_s()]),
        PanelAction::None
    ));
    assert_eq!(
        sheet
            .sheet()
            .keymap()
            .binding(crate::keymap::Action::SaveDefault),
        None
    );
}
