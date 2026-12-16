use agent::capabilities_core::{CapabilityGroup, CapabilitySetting};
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
        CapabilityKind::Slot("store")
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

/// A store backend with settings.
struct Backend(&'static str, &'static [CapabilitySetting]);

impl Capability for Backend {
    fn name(&self) -> &'static str {
        self.0
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Slot("store")
    }

    fn description(&self) -> &'static str {
        "A search backend"
    }

    fn display_name(&self) -> &'static str {
        match self.0 {
            "store-a" => "Store A",
            "store-b" => "Store B",
            other => other,
        }
    }

    fn group(&self) -> CapabilityGroup {
        CapabilityGroup::Web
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

/// Two store backends (one keyed, one not), a mandatory capability
/// and an open one.
fn registry() -> Arc<Registry> {
    let registry = Registry::new();
    registry.register(|_| Arc::new(Backend("store-a", KEYLESS_SETTINGS)));
    registry.register(|_| Arc::new(Backend("store-b", KEYED_SETTINGS)));
    registry.register(|_| Arc::new(MandatoryCap("memory")));
    registry.register(|_| Arc::new(OpenCap("viewer")));
    Arc::new(registry)
}

fn node(id: &str) -> CapabilityNode {
    CapabilityNode {
        slot: None,
        id: id.into(),
        name: id.into(),
        description: String::new(),
        group: CapabilityGroup::Tools,
        selected: false,
        enabled: true,
        locked: false,
        settings: &[],
        values: Vec::new(),
    }
}

/// The sub-screen of capability `id`, its first setting focused.
fn settings_of(cfg: &Config, registry: Arc<Registry>, id: &str) -> CapabilitiesSheet {
    CapabilitiesSheet::opened(cfg, registry, id)
}

/// Drive `sheet` with `keys`; the last answer.
fn drive(sheet: &mut CapabilitiesSheet, cfg: &mut Arc<Config>, keys: &[KeyEvent]) -> PanelAction {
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

/// A switch says `on` or `off`, and a capability that cannot change is
/// `locked`.
#[test]
fn toggles_say_on_off_or_locked() {
    let capability = node("viewer");
    assert_eq!(toggle_row(&capability).kind, RowKind::Toggle { on: true });
    let off = CapabilityNode {
        enabled: false,
        ..capability.clone()
    };
    assert_eq!(toggle_row(&off).kind, RowKind::Toggle { on: false });
    let locked = CapabilityNode {
        locked: true,
        ..capability
    };
    assert_eq!(toggle_row(&locked).kind, RowKind::Locked);
}

#[test]
fn disabled_configured_slot_is_not_effectively_selected() {
    let mut cfg = Config::default();
    cfg.set_capability_slot("store", "store-b");
    cfg.capabilities
        .entry("store-b".into())
        .or_default()
        .enabled = false;

    let capabilities: Vec<Arc<dyn Capability>> =
        vec![Arc::new(SlotCap("store-a")), Arc::new(SlotCap("store-b"))];

    let statuses = capability_statuses_from(&cfg, &capabilities);
    let store_b = statuses
        .iter()
        .find(|status| status.capability().name() == "store-b")
        .expect("store-b has a status");
    assert!(!store_b.enabled());
    assert!(!store_b.selected());
    assert!(!store_b.active());
}

#[test]
fn mandatory_capabilities_render_as_locked_capabilities_not_group() {
    let registry = Registry::new();
    registry.register(|_| Arc::new(MandatoryCap("profile")));
    registry.register(|_| Arc::new(MandatoryCap("redaction")));

    let nodes = build_rows(&Config::default(), &registry);

    let names: Vec<(usize, &str, bool)> = nodes
        .iter()
        .filter_map(|node| match node {
            Node::Capability { level, capability } => {
                Some((*level, capability.name.as_str(), capability.locked))
            }
            Node::Group { .. } => None,
        })
        .collect();
    assert_eq!(
        names,
        [(0, "profile", true), (0, "redaction", true)],
        "mandatory capabilities are not nested under a parent group: {nodes:#?}"
    );
    assert_eq!(nodes.len(), 2, "no Mandatory section: {nodes:#?}");
}

/// The list is grouped as the settings mockup groups it: each capability
/// under its own group, the groups in `CapabilityGroup::ALL`'s order, the
/// capabilities in registration order, each with its own display name and
/// description; a slot's switch sits in its members' group.
#[test]
fn the_list_groups_capabilities_by_their_own_group() {
    let sheet = CapabilitiesSheet::new(&Config::default(), registry());
    let rows: Vec<(&str, Option<&str>, &str)> = sheet
        .sheet()
        .rows()
        .iter()
        .map(|row| {
            (
                row.label.as_str(),
                row.group.as_deref(),
                row.description.as_str(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("memory", Some("Tools"), ""),
            ("viewer", Some("Tools"), ""),
            (
                "store",
                Some("Search and web"),
                "One backend at a time, picked in your config"
            ),
        ]
    );
}

/// The list: the slot is one toggle, `on` while a provider holds it (the
/// provider is the config's pick, never chosen here), a mandatory capability
/// is locked, an open one a toggle; no provider has a row of its own.
#[test]
fn the_list_shows_a_slot_as_one_toggle() {
    let sheet = CapabilitiesSheet::new(&Config::default(), registry());
    assert_eq!(kind_of(&sheet, "slot:store"), &RowKind::Toggle { on: true });
    assert_eq!(kind_of(&sheet, "cap:memory"), &RowKind::Locked);
    assert_eq!(kind_of(&sheet, "cap:viewer"), &RowKind::Toggle { on: true });
    assert!(
        sheet
            .sheet()
            .rows()
            .iter()
            .all(|row| !row.id.starts_with("cap:store")
                && !matches!(row.kind, RowKind::Choice { .. }))
    );
}

/// `enter` on the slot turns every provider off, then every one on again,
/// the provider chosen keeping the slot: off, and on with that provider,
/// as the config said before. It opens nothing; `space` toggles nothing.
#[test]
fn the_slot_toggle_turns_its_backends_off_and_on_with_its_provider() {
    let mut chosen = Config::default();
    chosen.set_capability_slot("store", "store-b");
    let mut cfg = Arc::new(chosen);
    let mut sheet = CapabilitiesSheet::new(&cfg, registry());
    sheet.sheet_mut().set_focus("slot:store");
    let enter = key(KeyCode::Enter);
    let in_use = |cfg: &Config| {
        let on = ["store-a", "store-b"]
            .iter()
            .any(|id| cfg.capability_enabled(id));
        (on, cfg.capability_slots().get("store").cloned())
    };
    assert_eq!(in_use(&cfg), (true, Some("store-b".to_string())));

    assert!(matches!(
        drive(&mut sheet, &mut cfg, &[enter]),
        PanelAction::ReloadConfig
    ));
    assert_eq!(
        kind_of(&sheet, "slot:store"),
        &RowKind::Toggle { on: false }
    );
    assert!(!cfg.capabilities["store-b"].enabled);
    assert!(!cfg.capabilities["store-a"].enabled);
    assert_eq!(in_use(&cfg), (false, Some("store-b".to_string())));

    assert!(sheet.sub.is_none(), "no sub-screen");
    assert_eq!(
        sheet.sheet().focused().map(|row| row.id.as_str()),
        Some("slot:store"),
        "the focus stays on the toggle"
    );

    // `space` toggles nothing: it is filter text.
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &[key(KeyCode::Char(' '))]),
        PanelAction::None
    ));
    assert_eq!(sheet.sheet().filter_text(), " ");
    assert_eq!(in_use(&cfg), (false, Some("store-b".to_string())));
    drive(&mut sheet, &mut cfg, &[key(KeyCode::Backspace)]);

    drive(&mut sheet, &mut cfg, &[enter]);
    assert_eq!(kind_of(&sheet, "slot:store"), &RowKind::Toggle { on: true });
    assert_eq!(in_use(&cfg), (true, Some("store-b".to_string())));
    assert_eq!(
        cfg.capability_slots().get("store").map(String::as_str),
        Some("store-b"),
        "the config format is the slot's own"
    );
}

/// A capability's sub-screen holds its switch, then its settings under its
/// name; a keyless one has only its result limit, shown with its default.
/// `esc` is back, never close.
#[test]
fn a_capabilitys_settings_open_under_its_switch() {
    let cfg = Config::default();
    let sheet = settings_of(&cfg, registry(), "store-b");
    assert_eq!(focused(&sheet), "set:store-b/api_key");
    assert_eq!(sheet.sheet().title(), "Store B");
    let ids: Vec<&str> = sheet
        .sheet()
        .rows()
        .iter()
        .map(|row| row.id.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "cap:store-b",
            "set:store-b/api_key",
            "set:store-b/max_results"
        ]
    );
    let hints = sheet.sheet().keymap();
    assert!(hints.binding(crate::keymap::Action::Back).is_some());
    assert_eq!(hints.binding(crate::keymap::Action::Close), None);

    let sheet = settings_of(&cfg, registry(), "store-a");
    assert_eq!(focused(&sheet), "set:store-a/max_results");
    let rows = sheet.sheet().rows();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].group.as_deref(), Some("Store A settings"));
    assert_eq!(rows[1].label, "Max results per search");
    assert!(crate::format::is_label(&rows[1].label));
    assert_eq!(
        rows[1].kind,
        RowKind::Value {
            value: None,
            unset: "10  default".into()
        }
    );
}

/// A number saved through the field editor is normalized; an empty field
/// resets it to its default, and anything else but a positive number is
/// refused with a notice and leaves the saved value alone.
#[test]
fn a_setting_saves_through_the_field_editor() {
    let mut cfg = Arc::new(Config::default());
    let mut sheet = settings_of(&cfg, registry(), "store-a");
    let mut keys = vec![key(KeyCode::Enter)];
    keys.extend("15".chars().map(|ch| key(KeyCode::Char(ch))));
    keys.push(key(KeyCode::Enter));
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &keys),
        PanelAction::ReloadConfig
    ));
    assert_eq!(
        cfg.capability_config_value("store-a", "max_results"),
        Some(&serde_json::json!(15))
    );
    sheet.sheet_mut().set_focus("set:store-a/max_results");
    for bad in ["0", "many"] {
        let mut keys = vec![
            key(KeyCode::Enter),
            KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
        ];
        keys.extend(bad.chars().map(|ch| key(KeyCode::Char(ch))));
        keys.push(key(KeyCode::Enter));
        let PanelAction::Message(words) = drive(&mut sheet, &mut cfg, &keys) else {
            panic!("{bad} is refused with a notice");
        };
        assert_eq!(
            words,
            "Max results per search must be a whole number from 1."
        );
        assert_eq!(
            cfg.capability_config_value("store-a", "max_results"),
            Some(&serde_json::json!(15)),
            "{bad} kept the saved value"
        );
        sheet.sheet_mut().set_focus("set:store-a/max_results");
    }
    let keys = [
        key(KeyCode::Enter),
        KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
        key(KeyCode::Enter),
    ];
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &keys),
        PanelAction::ReloadConfig
    ));
    assert_eq!(cfg.capability_config_value("store-a", "max_results"), None);
}

#[test]
fn typed_setting_normalizes_positive_integers_or_resets() {
    let setting = KEYLESS_SETTINGS[0];
    assert_eq!(
        setting.normalize_input(" 15 "),
        Ok(Some(serde_json::json!(15)))
    );
    assert!(setting.normalize_input("0").is_err());
    assert!(setting.normalize_input("many").is_err());
    assert_eq!(setting.normalize_input(""), Ok(None));
}

/// A paste lands in the field being edited, control characters dropped,
/// and never saves it; with no field open on the key row it is dropped, so
/// a pasted key never shows in clear on the filter row or in `Debug`.
#[test]
fn paste_appends_into_active_field_without_saving() {
    let mut cfg = Arc::new(Config::default());
    let mut sheet = settings_of(&cfg, registry(), "store-b");
    sheet.sheet_mut().paste("pasted-exa-key");
    assert_eq!(cfg.capability_config_value("store-b", "api_key"), None);
    let debug = format!("{sheet:?}");
    assert!(!debug.contains("pasted-exa-key"), "{debug}");
    assert!(!format!("{:?}", sheet.sheet().rows()).contains("pasted-exa-key"));
    assert!(sheet
        .sheet()
        .keymap()
        .binding(crate::keymap::Action::SaveField)
        .is_none());

    let mut sheet = settings_of(&cfg, registry(), "store-b");
    drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]);
    sheet.sheet_mut().paste("exa-");
    sheet.sheet_mut().paste("key\n");
    assert!(sheet
        .sheet()
        .keymap()
        .binding(crate::keymap::Action::SaveField)
        .is_some());
    assert_eq!(cfg.capability_config_value("store-b", "api_key"), None);
    drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]);
    assert_eq!(
        cfg.capability_config_value("store-b", "api_key"),
        Some(&serde_json::json!("exa-key"))
    );
}

/// A secret is never held by the sheet: it shows its mask and `set`, its
/// field starts empty, and neither `Debug` nor the drawn field shows it.
#[test]
fn sensitive_values_and_edit_buffers_are_redacted_from_panel_state_debug() {
    let mut cfg = Config::default();
    cfg.set_capability_config_str("store-b", "api_key", "super-secret-key");
    let mut cfg = Arc::new(cfg);
    let mut sheet = settings_of(&cfg, registry(), "store-b");

    assert_eq!(
        kind_of(&sheet, "set:store-b/api_key"),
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

/// The io capability as the page reads it: its name and the settings the real
/// one declares on this platform.
struct FakeIo;

impl Capability for FakeIo {
    fn name(&self) -> &'static str {
        agent::capabilities_core::sandbox::CAPABILITY
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Slot("io")
    }

    fn group(&self) -> CapabilityGroup {
        CapabilityGroup::Core
    }

    fn settings(&self) -> &'static [CapabilitySetting] {
        agent::capabilities_core::sandbox::SETTINGS
    }
}

fn io_sheet() -> CapabilitiesSheet {
    let registry = Registry::new();
    registry.register(|_| Arc::new(FakeIo));
    settings_of(&Config::default(), Arc::new(registry), "io-local")
}

#[cfg(all(unix, not(lulu_no_sandbox)))]
mod with_a_sandbox {
    use super::*;

    /// io's sub-screen keeps the foreground budget, and a line says where its
    /// sandbox settings went: `enter` on its link opens Settings › Security
    /// on the sandbox switch.
    #[test]
    fn io_points_to_security_and_the_link_opens_it() {
        let mut sheet = io_sheet();
        let ids: Vec<String> = sheet
            .sheet()
            .rows()
            .iter()
            .map(|row| row.id.clone())
            .collect();
        assert_eq!(
            ids,
            [
                "cap:io-local".to_string(),
                "set:io-local/bash_foreground_secs".to_string(),
                "link:security".to_string(),
            ]
        );
        let link = &sheet.sheet().rows()[2];
        assert_eq!(link.label, "The sandbox's settings are on Security.");
        sheet.sheet_mut().set_focus("link:security");
        let mut cfg = Arc::new(Config::default());
        let action = drive(&mut sheet, &mut cfg, &[key(KeyCode::Enter)]);
        let PanelAction::OpenSettings { tab, row } = action else {
            panic!("{action:?}");
        };
        assert_eq!(tab, crate::panels::SettingsTab::Security);
        assert_eq!(row, "set:io-local/sandbox");
    }
}

#[cfg(any(not(unix), lulu_no_sandbox))]
mod without_a_sandbox {
    use super::*;

    /// With no sandbox there is nothing to point to.
    #[test]
    fn io_has_no_link_to_settings_that_are_not_there() {
        let sheet = io_sheet();
        assert!(sheet
            .sheet()
            .rows()
            .iter()
            .all(|row| row.id != "link:security"));
    }
}
