use agent::capabilities_core::{CapabilityGroup, CapabilitySetting};
use agent::capability_rows::{setting_of, slot_members, KeyState};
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
        "A search backend"
    }

    fn display_name(&self) -> &'static str {
        match self.0 {
            "web-search-ddg" => "DuckDuckGo",
            "web-search-exa" => "Exa",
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
        group: CapabilityGroup::Tools,
        selected: false,
        enabled: true,
        locked: false,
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

/// A switch says `on` or `off`, and a capability that cannot change is
/// `locked`.
#[test]
fn toggles_say_on_off_or_locked() {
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
    let registry = Registry::new();
    registry.register(|_| Arc::new(MandatoryCap("profile")));
    registry.register(|_| Arc::new(MandatoryCap("redaction")));

    let nodes = build_rows(&Config::default(), &registry);

    let names: Vec<(usize, &str, bool)> = nodes
        .iter()
        .filter_map(|node| match node {
            Node::Capability { level, cap } => Some((*level, cap.name.as_str(), cap.locked)),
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
            ("browser", Some("Tools"), ""),
            (
                "web search",
                Some("Search and web"),
                "One backend at a time, chosen in Integrations"
            ),
        ]
    );
}

/// The list: the slot is one toggle, `on` while a provider holds it (the
/// provider is chosen in Integrations, never here), a mandatory capability
/// is locked, an open one a toggle; no provider has a row of its own.
#[test]
fn the_list_shows_a_slot_as_one_toggle() {
    let sheet = CapabilitiesSheet::new(&Config::default(), registry());
    assert_eq!(
        kind_of(&sheet, "slot:web-search"),
        &RowKind::Toggle { on: true }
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
        .all(|row| !row.id.starts_with("cap:web-search")
            && !matches!(row.kind, RowKind::Choice { .. })));
}

/// `enter` on the slot turns every provider off, then every one on again,
/// the provider chosen keeping the slot: off, and on with that provider,
/// as the config said before. It opens nothing; `space` toggles nothing.
#[test]
fn the_slot_toggle_turns_web_search_off_and_on_with_its_provider() {
    let mut chosen = Config::default();
    chosen.set_capability_slot("web-search", "web-search-exa");
    let mut cfg = Arc::new(chosen);
    let mut sheet = CapabilitiesSheet::new(&cfg, registry());
    sheet.sheet_mut().set_focus("slot:web-search");
    let enter = key(KeyCode::Enter);
    let in_use = |cfg: &Config| {
        let (members, on) = slot_members(cfg, &registry(), "web-search");
        let chosen = members
            .into_iter()
            .find(|member| member.chosen)
            .map(|member| member.id);
        (on, chosen)
    };
    assert_eq!(in_use(&cfg), (true, Some("web-search-exa".to_string())));

    assert!(matches!(
        drive(&mut sheet, &mut cfg, &[enter]),
        PanelAction::ReloadConfig
    ));
    assert_eq!(
        kind_of(&sheet, "slot:web-search"),
        &RowKind::Toggle { on: false }
    );
    assert!(!cfg.capabilities["web-search-exa"].enabled);
    assert!(!cfg.capabilities["web-search-ddg"].enabled);
    assert_eq!(in_use(&cfg), (false, Some("web-search-exa".to_string())));

    assert!(sheet.sub.is_none(), "no sub-screen");
    assert_eq!(
        sheet.sheet().focused().map(|row| row.id.as_str()),
        Some("slot:web-search"),
        "the focus stays on the toggle"
    );

    // `space` toggles nothing: it is filter text.
    assert!(matches!(
        drive(&mut sheet, &mut cfg, &[key(KeyCode::Char(' '))]),
        PanelAction::None
    ));
    assert_eq!(sheet.sheet().filter_text(), " ");
    assert_eq!(in_use(&cfg), (false, Some("web-search-exa".to_string())));
    drive(&mut sheet, &mut cfg, &[key(KeyCode::Backspace)]);

    drive(&mut sheet, &mut cfg, &[enter]);
    assert_eq!(
        kind_of(&sheet, "slot:web-search"),
        &RowKind::Toggle { on: true }
    );
    assert_eq!(in_use(&cfg), (true, Some("web-search-exa".to_string())));
    assert_eq!(
        cfg.capability_slots().get("web-search").map(String::as_str),
        Some("web-search-exa"),
        "the config format is the slot's own"
    );
}

/// The slot's members as the integrations page lists them: every provider,
/// sorted, the one in use chosen, each key's state; while the slot is off
/// the chosen one is the one turning it on brings back (the first
/// registered, when none is configured).
#[test]
fn slot_members_list_every_provider_with_its_key() {
    let (members, on) = slot_members(&Config::default(), &registry(), "web-search");
    assert!(on);
    let ids: Vec<&str> = members.iter().map(|member| member.id.as_str()).collect();
    assert_eq!(ids, ["web-search-ddg", "web-search-exa"]);
    assert!(members[0].chosen && !members[1].chosen);
    assert_eq!(members[0].key, KeyState::NotNeeded);
    assert_eq!(members[1].key, KeyState::NotSet);
    assert!(members.iter().all(|member| member.has_settings));
    assert_eq!(members[0].name, "DuckDuckGo");

    let mut cfg = Config::default();
    cfg.set_capability_config_str("web-search-exa", "api_key", "secret");
    for id in ["web-search-ddg", "web-search-exa"] {
        cfg.capabilities.entry(id.into()).or_default().enabled = false;
    }
    let (members, on) = slot_members(&cfg, &registry(), "web-search");
    assert!(!on);
    assert_eq!(members[1].key, KeyState::Set);
    assert!(members[0].chosen, "the first registered comes back");
    cfg.set_capability_slot("web-search", "web-search-exa");
    let (members, _) = slot_members(&cfg, &registry(), "web-search");
    assert!(members[1].chosen && !members[0].chosen);

    assert_eq!(KeyState::NotNeeded.words(), "no key needed");
    assert_eq!(KeyState::Set.words(), "••••••••  set");
    assert_eq!(KeyState::NotSet.words(), "not set");
    assert!(slot_members(&cfg, &registry(), "io").0.is_empty());
}

/// A provider's settings open on the first: only its settings, under its
/// name, with no group heading; a keyless provider has only its result
/// limit, shown with its default. `esc` is back, never close.
#[test]
fn a_providers_settings_open_on_the_first() {
    let cfg = Config::default();
    let sheet = CapabilitiesSheet::settings_of(&cfg, registry(), "web-search-exa");
    assert_eq!(focused(&sheet), "set:web-search-exa/api_key");
    assert_eq!(sheet.sheet().title(), "Exa");
    let ids: Vec<&str> = sheet
        .sheet()
        .rows()
        .iter()
        .map(|row| row.id.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "set:web-search-exa/api_key",
            "set:web-search-exa/max_results"
        ]
    );
    let hints = sheet.sheet().keymap();
    assert!(hints.binding(crate::keymap::Action::Back).is_some());
    assert_eq!(hints.binding(crate::keymap::Action::Close), None);

    let sheet = CapabilitiesSheet::settings_of(&cfg, registry(), "web-search-ddg");
    assert_eq!(focused(&sheet), "set:web-search-ddg/max_results");
    let ddg = sheet.sheet().rows();
    assert_eq!(ddg.len(), 1);
    assert_eq!(ddg[0].group, None);
    assert_eq!(ddg[0].label, "Max results per search");
    assert!(crate::format::is_label(&ddg[0].label));
    assert_eq!(
        ddg[0].kind,
        RowKind::Value {
            value: None,
            unset: "10  default".into()
        }
    );

    // The palette lists them under the provider's name.
    let rows = slot_settings_rows(&cfg, &registry(), "web-search");
    let labels: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "DuckDuckGo › Max results per search",
            "Exa › API key",
            "Exa › Max results per search"
        ]
    );
    assert_eq!(setting_of(&rows[1].id), Some(("web-search-exa", "api_key")));
}

/// A number saved through the field editor is normalized; an empty field
/// resets it to its default, and anything else but a positive number is
/// refused with a notice and leaves the saved value alone.
#[test]
fn a_setting_saves_through_the_field_editor() {
    let mut cfg = Arc::new(Config::default());
    let mut sheet = CapabilitiesSheet::settings_of(&cfg, registry(), "web-search-ddg");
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
            cfg.capability_config_value("web-search-ddg", "max_results"),
            Some(&serde_json::json!(15)),
            "{bad} kept the saved value"
        );
        sheet
            .sheet_mut()
            .set_focus("set:web-search-ddg/max_results");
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
    assert_eq!(
        cfg.capability_config_value("web-search-ddg", "max_results"),
        None
    );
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
    let mut sheet = CapabilitiesSheet::settings_of(&cfg, registry(), "web-search-exa");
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

    let mut sheet = CapabilitiesSheet::settings_of(&cfg, registry(), "web-search-exa");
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
    let mut sheet = CapabilitiesSheet::settings_of(&cfg, registry(), "web-search-exa");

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
