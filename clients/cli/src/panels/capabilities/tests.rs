use agent::capabilities_core::CapabilitySetting;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::*;
use crate::panels::sheet::RowKind;
use crate::panels::sheet::SheetOwner;

struct SlotCap(&'static str);

impl Capability for SlotCap {
    fn name(&self) -> &'static str {
        self.0
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Slot("web-search")
    }
}

struct MandatoryCap(&'static str);

impl Capability for MandatoryCap {
    fn name(&self) -> &'static str {
        self.0
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Mandatory
    }
}

const KEYED_SETTINGS: &[CapabilitySetting] = &[
    CapabilitySetting::text("api_key", "API key", "", true),
    CapabilitySetting::positive_integer("max_results", "Max results per search", 10),
];
const KEYLESS_SETTINGS: &[CapabilitySetting] = &[CapabilitySetting::positive_integer(
    "max_results",
    "Max results per search",
    10,
)];

/// A web-search backend with settings.
struct Backend(&'static str, &'static [CapabilitySetting]);

impl Capability for Backend {
    fn name(&self) -> &'static str {
        self.0
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Slot("web-search")
    }

    fn description(&self) -> &'static str {
        "A search backend."
    }

    fn settings(&self) -> &'static [CapabilitySetting] {
        self.1
    }
}

/// An open capability.
struct OpenCap(&'static str);

impl Capability for OpenCap {
    fn name(&self) -> &'static str {
        self.0
    }
}

/// Two web-search backends (one keyed, one not), a mandatory capability
/// and an open one.
fn registry() -> Arc<Registry> {
    let registry = Registry::new();
    registry.register(|_| Arc::new(Backend("web-search-ddg", KEYLESS_SETTINGS)));
    registry.register(|_| Arc::new(Backend("web-search-exa", KEYED_SETTINGS)));
    registry.register(|_| Arc::new(MandatoryCap("memory")));
    registry.register(|_| Arc::new(OpenCap("browser")));
    Arc::new(registry)
}

fn node(id: &str) -> CapabilityNode {
    CapabilityNode {
        slot: None,
        id: id.into(),
        name: id.into(),
        description: String::new(),
        selected: false,
        enabled: true,
        locked: false,
        multi_slot: false,
        settings: &[],
        values: Vec::new(),
    }
}

/// Drive `sheet` with `keys`; the last answer.
fn drive(sheet: &mut CapabilitiesSheet, cfg: &mut Arc<Config>, keys: &[KeyEvent]) -> PanelAction {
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

fn focused(sheet: &CapabilitiesSheet) -> String {
    sheet
        .sheet()
        .focused()
        .map(|row| row.id.clone())
        .unwrap_or_default()
}

fn kind_of<'a>(sheet: &'a CapabilitiesSheet, id: &str) -> &'a RowKind {
    &sheet
        .sheet()
        .rows()
        .iter()
        .find(|row| row.id == id)
        .unwrap_or_else(|| panic!("no {id}: {:#?}", sheet.sheet().rows()))
        .kind
}

/// A slot's backends are choose-one rows: the one holding the slot is
/// chosen only while the slot is on.
#[test]
fn multi_slot_children_are_always_radio_markers() {
    let disabled_selected = CapabilityNode {
        slot: Some("web-search"),
        selected: true,
        enabled: false,
        multi_slot: true,
        ..node("web-search-exa")
    };
    let enabled_unselected = CapabilityNode {
        selected: false,
        enabled: true,
        ..disabled_selected.clone()
    };
    let chosen = |cap: &CapabilityNode, parent_disabled| member_row(cap, parent_disabled).kind;
    assert_eq!(
        chosen(&disabled_selected, false),
        RowKind::Choice { chosen: true }
    );
    assert_eq!(
        chosen(&enabled_unselected, false),
        RowKind::Choice { chosen: false }
    );
    assert_eq!(
        chosen(&disabled_selected, true),
        RowKind::Choice { chosen: false }
    );
}

/// A switch says `on` or `off`, a capability that cannot change is
/// `locked`, and a slot with some backends off is `off` and says so.
#[test]
fn toggles_say_on_off_mixed_or_locked() {
    let cap = node("browser");
    assert_eq!(toggle_row(&cap).kind, RowKind::Toggle { on: true });
    let off = CapabilityNode {
        enabled: false,
        ..cap.clone()
    };
    assert_eq!(toggle_row(&off).kind, RowKind::Toggle { on: false });
    let locked = CapabilityNode {
        locked: true,
        ..cap
    };
    assert_eq!(toggle_row(&locked).kind, RowKind::Locked);
    assert_eq!(
        member_row(&locked, false).kind,
        RowKind::Locked,
        "locked whatever its slot does"
    );
    let mixed = slot_row("Web search", GroupState::Mixed);
    assert_eq!(mixed.kind, RowKind::Toggle { on: false });
    assert!(mixed.detail.contains("Some backends are off"), "{mixed:?}");
    assert_eq!(
        slot_row("Web search", GroupState::Enabled).kind,
        RowKind::Toggle { on: true }
    );
    assert_eq!(
        slot_row("Web search", GroupState::Locked).kind,
        RowKind::Locked
    );
}

#[test]
fn disabled_configured_slot_is_not_effectively_selected() {
    let mut cfg = Config::default();
    cfg.set_capability_slot("web-search", "web-search-exa");
    cfg.capabilities
        .entry("web-search-exa".into())
        .or_default()
        .enabled = false;

    let caps: Vec<Arc<dyn Capability>> = vec![
        Arc::new(SlotCap("web-search-ddg")),
        Arc::new(SlotCap("web-search-exa")),
    ];

    let statuses = capability_statuses_from(&cfg, &caps);
    let exa = statuses
        .iter()
        .find(|status| status.capability().name() == "web-search-exa")
        .expect("Exa status exists");
    assert!(!exa.enabled());
    assert!(!exa.selected());
    assert!(!exa.active());
}

#[test]
fn mandatory_capabilities_render_as_locked_capabilities_not_group() {
    let caps: Vec<Arc<dyn Capability>> = vec![
        Arc::new(MandatoryCap("profile")),
        Arc::new(MandatoryCap("redaction")),
    ];

    let groups = group_capabilities(&caps);

    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].label, "Profile");
    assert_eq!(groups[1].label, "Redaction");
    assert!(
        groups.iter().all(|group| group.caps.len() == 1),
        "mandatory capabilities should not be nested under a parent group"
    );
    assert!(
        groups.iter().all(|group| group.label != "Mandatory"),
        "locked mandatory capabilities should not need a Mandatory section"
    );
}

/// The list: the slot is one link showing the backend in use, a mandatory
/// capability is locked, an open one a toggle; the backends are only on
/// the slot's sub-screen.
#[test]
fn the_list_shows_a_slot_as_one_link() {
    let sheet = CapabilitiesSheet::new(&Config::default(), registry());
    assert_eq!(
        kind_of(&sheet, "slot:Web search"),
        &RowKind::Link {
            value: "DuckDuckGo".into()
        }
    );
    assert_eq!(kind_of(&sheet, "cap:memory"), &RowKind::Locked);
    assert_eq!(
        kind_of(&sheet, "cap:browser"),
        &RowKind::Toggle { on: true }
    );
    assert!(sheet
        .sheet()
        .rows()
        .iter()
        .all(|row| !row.id.starts_with("cap:web-search")));
}

/// `enter` opens the slot's sub-screen: its switch, its backends, each
/// backend's settings; `esc` goes back to the list, the link still focused.
#[test]
fn the_slot_opens_a_sub_screen_and_esc_goes_back() {
    let mut cfg = Arc::new(Config::default());
    let mut sheet = CapabilitiesSheet::new(&cfg, registry());
    sheet.list.set_focus("slot:Web search");
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]),
        PanelAction::None
    ));
    assert!(sheet.sub.is_some());
    let ids: Vec<&str> = sheet
        .sheet()
        .rows()
        .iter()
        .map(|row| row.id.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "slot",
            "cap:web-search-ddg",
            "cap:web-search-exa",
            "set:web-search-ddg/max_results",
            "set:web-search-exa/api_key",
            "set:web-search-exa/max_results",
        ]
    );
    let hints = sheet.sheet().keymap();
    assert_eq!(
        hints
            .binding(crate::keymap::Action::Back)
            .map(crate::keymap::Binding::label),
        Some("esc".to_string())
    );
    assert_eq!(hints.binding(crate::keymap::Action::Close), None);

    // `esc` in a sub-screen is one level back, never a close.
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &[key(KeyCode::Esc)]),
        PanelAction::None
    ));
    assert!(sheet.sub.is_none());
    assert_eq!(focused(&sheet), "slot:Web search");
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &[key(KeyCode::Esc)]),
        PanelAction::Close
    ));
}

/// Choosing a backend takes the slot; the switch turns every backend off,
/// and the list's link says `off`.
#[test]
fn a_backend_takes_the_slot_and_the_switch_turns_it_off() {
    let mut cfg = Arc::new(Config::default());
    let mut sheet = CapabilitiesSheet::opened_on(&cfg, registry(), "web-search-exa");
    sheet.sheet_mut().set_focus("cap:web-search-exa");
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]),
        PanelAction::ReloadConfig
    ));
    assert_eq!(
        kind_of(&sheet, "cap:web-search-exa"),
        &RowKind::Choice { chosen: true }
    );
    assert_eq!(
        kind_of(&sheet, "cap:web-search-ddg"),
        &RowKind::Choice { chosen: false }
    );

    sheet.sheet_mut().set_focus("slot");
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &[key(KeyCode::Char(' '))]),
        PanelAction::ReloadConfig
    ));
    assert_eq!(kind_of(&sheet, "slot"), &RowKind::Toggle { on: false });
    assert!(!cfg.capabilities["web-search-exa"].enabled);
    drive(&mut sheet, &mut cfg, &[key(KeyCode::Esc)]);
    assert_eq!(
        kind_of(&sheet, "slot:Web search"),
        &RowKind::Link {
            value: "off".into()
        }
    );
}

/// `/exa` opens on the backend's first setting; a keyless backend has only
/// its result limit, shown with its default.
#[test]
fn a_backend_opens_on_its_first_setting() {
    let cfg = Config::default();
    let sheet = CapabilitiesSheet::opened_on(&cfg, registry(), "web-search-exa");
    assert_eq!(focused(&sheet), "set:web-search-exa/api_key");
    let sheet = CapabilitiesSheet::opened_on(&cfg, registry(), "web-search-ddg");
    assert_eq!(focused(&sheet), "set:web-search-ddg/max_results");
    let ddg: Vec<_> = sheet
        .sheet()
        .rows()
        .iter()
        .filter(|row| row.group.as_deref() == Some("DuckDuckGo settings"))
        .collect();
    assert_eq!(ddg.len(), 1);
    assert_eq!(ddg[0].label, "Max results per search");
    assert!(crate::format::is_label(&ddg[0].label));
    assert_eq!(
        ddg[0].kind,
        RowKind::Value {
            value: None,
            unset: "10  default".into()
        }
    );
}

/// A number saved through the field editor is normalized; anything but a
/// positive number resets it to its default.
#[test]
fn a_setting_saves_through_the_field_editor() {
    let mut cfg = Arc::new(Config::default());
    let mut sheet = CapabilitiesSheet::opened_on(&cfg, registry(), "web-search-ddg");
    let mut keys = vec![key(KeyCode::Enter)];
    keys.extend("15".chars().map(|ch| key(KeyCode::Char(ch))));
    keys.push(key(KeyCode::Enter));
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &keys),
        PanelAction::ReloadConfig
    ));
    assert_eq!(
        cfg.capability_config_value("web-search-ddg", "max_results"),
        Some(&serde_json::json!(15))
    );
    sheet
        .sheet_mut()
        .set_focus("set:web-search-ddg/max_results");
    let keys = [
        key(KeyCode::Enter),
        KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
        key(KeyCode::Char('0')),
        key(KeyCode::Enter),
    ];
    drive(&mut sheet, &mut cfg, &keys);
    assert_eq!(
        cfg.capability_config_value("web-search-ddg", "max_results"),
        None
    );
}

#[test]
fn typed_setting_normalizes_positive_integers_or_resets() {
    let setting = KEYLESS_SETTINGS[0];
    assert_eq!(setting.normalize_input(" 15 "), Some(serde_json::json!(15)));
    assert_eq!(setting.normalize_input("0"), None);
    assert_eq!(setting.normalize_input("many"), None);
    assert_eq!(setting.normalize_input(""), None);
}

/// A paste lands in the field being edited, control characters dropped,
/// and never saves it; with no field open on the key row it is dropped, so
/// a pasted key never shows in clear on the filter row or in `Debug`.
#[test]
fn paste_appends_into_active_field_without_saving() {
    let mut cfg = Arc::new(Config::default());
    let mut sheet = CapabilitiesSheet::opened_on(&cfg, registry(), "web-search-exa");
    sheet.sheet_mut().paste("pasted-exa-key");
    assert_eq!(
        cfg.capability_config_value("web-search-exa", "api_key"),
        None
    );
    let debug = format!("{sheet:?}");
    assert!(!debug.contains("pasted-exa-key"), "{debug}");
    assert!(!format!("{:?}", sheet.sheet().rows()).contains("pasted-exa-key"));
    assert!(sheet
        .sheet()
        .keymap()
        .binding(crate::keymap::Action::SaveField)
        .is_none());

    let mut sheet = CapabilitiesSheet::opened_on(&cfg, registry(), "web-search-exa");
    drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]);
    sheet.sheet_mut().paste("exa-");
    sheet.sheet_mut().paste("key\n");
    assert!(sheet
        .sheet()
        .keymap()
        .binding(crate::keymap::Action::SaveField)
        .is_some());
    assert_eq!(
        cfg.capability_config_value("web-search-exa", "api_key"),
        None
    );
    drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]);
    assert_eq!(
        cfg.capability_config_value("web-search-exa", "api_key"),
        Some(&serde_json::json!("exa-key"))
    );
}

/// A secret is never held by the sheet: it shows its mask and `set`, its
/// field starts empty, and neither `Debug` nor the drawn field shows it.
#[test]
fn sensitive_values_and_edit_buffers_are_redacted_from_panel_state_debug() {
    let mut cfg = Config::default();
    cfg.set_capability_config_str("web-search-exa", "api_key", "super-secret-key");
    let mut cfg = Arc::new(cfg);
    let mut sheet = CapabilitiesSheet::opened_on(&cfg, registry(), "web-search-exa");

    assert_eq!(
        kind_of(&sheet, "set:web-search-exa/api_key"),
        &RowKind::Value {
            value: None,
            unset: "••••••••  set".into()
        }
    );
    assert!(!format!("{sheet:?}").contains("super-secret-key"));

    drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]);
    let typed: Vec<KeyEvent> = "new-secret-key"
        .chars()
        .map(|ch| key(KeyCode::Char(ch)))
        .collect();
    drive(&mut sheet, &mut cfg, &typed);
    let debug = format!("{sheet:?}");
    assert!(!debug.contains("new-secret-key"), "{debug}");
    assert!(!debug.contains("super-secret-key"), "{debug}");
    assert!(debug.contains("<redacted>"), "{debug}");
}
