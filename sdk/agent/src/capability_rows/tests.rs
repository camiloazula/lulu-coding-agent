use super::*;
use crate::present::Frontend;

struct Backend(&'static str, &'static [CapabilitySetting]);

impl Capability for Backend {
    fn name(&self) -> &'static str {
        self.0
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Slot("web-search")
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

struct Mandatory(&'static str);

impl Capability for Mandatory {
    fn name(&self) -> &'static str {
        self.0
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Mandatory
    }
}

struct Open(&'static str, &'static [CapabilitySetting]);

impl Capability for Open {
    fn name(&self) -> &'static str {
        self.0
    }

    fn settings(&self) -> &'static [CapabilitySetting] {
        self.1
    }
}

const KEYED: &[CapabilitySetting] = &[
    CapabilitySetting::text("api_key", "API key", "", true),
    CapabilitySetting::positive_integer("max_results", "Max results per search", 10),
];
const KEYLESS: &[CapabilitySetting] = &[CapabilitySetting::positive_integer(
    "max_results",
    "Max results per search",
    10,
)];
const PLAIN: &[CapabilitySetting] = &[
    CapabilitySetting::boolean("headless", "headless", true),
    CapabilitySetting::text("chrome", "Chrome path:", "auto-detect", false),
];

fn registry() -> Registry {
    let registry = Registry::new();
    registry.register(|_| Arc::new(Backend("web-search-ddg", KEYLESS)));
    registry.register(|_| Arc::new(Backend("web-search-exa", KEYED)));
    registry.register(|_| Arc::new(Mandatory("memory")));
    registry.register(|_| Arc::new(Open("viewer", PLAIN)));
    registry
}

fn enabled(cfg: &Config, id: &str) -> bool {
    cfg.capabilities.get(id).is_none_or(|entry| entry.enabled)
}

/// The tree: by group, then in registration order; a slot with alternatives
/// is one group row followed by its members one level down.
#[test]
fn the_rows_are_ordered_by_group_with_a_slot_as_one_group() {
    let rows = build_rows(&Config::default(), &registry());
    let shape: Vec<String> = rows
        .iter()
        .map(|row| match row {
            Row::Group { slot, .. } => format!("group {slot}"),
            Row::Capability { level, cap } => format!("{level} {}", cap.id),
        })
        .collect();
    let position = |what: &str| shape.iter().position(|entry| entry == what).unwrap();
    assert!(position("group web-search") < position("1 web-search-ddg"));
    assert_eq!(
        position("1 web-search-ddg") + 1,
        position("1 web-search-exa")
    );
    assert!(shape.contains(&"0 memory".to_string()));
    assert!(shape.contains(&"0 viewer".to_string()));
    assert_eq!(slot_label("web-search"), "web search");
}

#[test]
fn a_mandatory_capability_is_locked_and_a_slot_of_them_is_locked() {
    let rows = build_rows(&Config::default(), &registry());
    let memory = find_capability(&rows, "memory").unwrap();
    assert!(memory.locked);
    let Some(Row::Group { state, .. }) = rows.iter().find(|row| matches!(row, Row::Group { .. }))
    else {
        panic!("no group: {rows:#?}");
    };
    assert_eq!(*state, GroupState::Enabled);
}

#[test]
fn a_secret_is_held_only_as_set() {
    let mut cfg = Config::default();
    cfg.set_capability_config_str("web-search-exa", "api_key", "sk-secret");
    let rows = build_rows(&cfg, &registry());
    let exa = find_capability(&rows, "web-search-exa").unwrap();
    assert_eq!(exa.values[0].as_deref(), Some(SECRET_SET));
    assert!(!format!("{rows:?}").contains("sk-secret"));
}

#[test]
fn slot_members_list_every_provider_with_its_key() {
    let (members, on) = slot_members(&Config::default(), &registry(), "web-search");
    assert!(on);
    let ids: Vec<&str> = members.iter().map(|member| member.id.as_str()).collect();
    assert_eq!(ids, ["web-search-ddg", "web-search-exa"]);
    assert!(members[0].chosen && !members[1].chosen);
    assert_eq!(members[0].key, KeyState::NotNeeded);
    assert_eq!(members[1].key, KeyState::NotSet);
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

    assert_eq!(KeyState::NotNeeded.words(), "no key needed");
    assert_eq!(KeyState::Set.words(), "••••••••  set");
    assert_eq!(KeyState::NotSet.words(), "not set");
    assert!(slot_members(&cfg, &registry(), "io").0.is_empty());
}

#[test]
fn row_ids_name_what_they_are_about() {
    assert_eq!(cap_id("viewer"), "cap:viewer");
    assert_eq!(slot_id("web-search"), "slot:web-search");
    let id = setting_id("web-search-exa", "api_key");
    assert_eq!(id, "set:web-search-exa/api_key");
    assert_eq!(setting_of(&id), Some(("web-search-exa", "api_key")));
    assert_eq!(setting_of("cap:viewer"), None);
}

#[test]
fn a_capability_toggles_and_a_locked_one_does_not() {
    let writer = ConfigWriter::test_sink();
    let mut cfg = Arc::new(Config::default());
    let mut global = Arc::clone(&cfg);
    let rows = build_rows(&cfg, &registry());

    assert!(toggle_capability(
        &rows,
        "viewer",
        &mut cfg,
        &mut global,
        &writer
    ));
    assert!(!enabled(&cfg, "viewer"));
    assert!(!enabled(&global, "viewer"));
    let rows = build_rows(&cfg, &registry());
    assert!(toggle_capability(
        &rows,
        "viewer",
        &mut cfg,
        &mut global,
        &writer
    ));
    assert!(enabled(&cfg, "viewer"));

    assert!(!toggle_capability(
        &rows,
        "memory",
        &mut cfg,
        &mut global,
        &writer
    ));
    assert!(!toggle_capability(
        &rows,
        "nothing",
        &mut cfg,
        &mut global,
        &writer
    ));
}

/// The slot's switch turns every member off, and on again with the one
/// that held it.
#[test]
fn the_slot_toggle_turns_every_member_off_and_on() {
    let writer = ConfigWriter::test_sink();
    let mut cfg = Arc::new(Config::default());
    let mut global = Arc::clone(&cfg);
    cfg = {
        let mut chosen = (*cfg).clone();
        chosen.set_capability_slot("web-search", "web-search-exa");
        Arc::new(chosen)
    };
    let rows = build_rows(&cfg, &registry());
    assert!(toggle_slot(
        &rows,
        "web-search",
        &mut cfg,
        &mut global,
        &writer
    ));
    assert!(!enabled(&cfg, "web-search-ddg") && !enabled(&cfg, "web-search-exa"));
    let rows = build_rows(&cfg, &registry());
    assert!(toggle_slot(
        &rows,
        "web-search",
        &mut cfg,
        &mut global,
        &writer
    ));
    assert!(enabled(&cfg, "web-search-ddg") && enabled(&cfg, "web-search-exa"));
    assert!(!toggle_slot(&rows, "io", &mut cfg, &mut global, &writer));
}

#[test]
fn a_setting_is_saved_normalized_or_reset() {
    let writer = ConfigWriter::test_sink();
    let mut cfg = Arc::new(Config::default());
    let mut global = Arc::clone(&cfg);
    let rows = build_rows(&cfg, &registry());
    let id = setting_id("web-search-ddg", "max_results");

    assert_eq!(
        set_setting(&rows, &id, Some(" 15 "), &mut cfg, &mut global, &writer),
        SettingChange::Set
    );
    assert_eq!(
        cfg.capability_config_value("web-search-ddg", "max_results"),
        Some(&serde_json::json!(15))
    );
    // Empty input is a deliberate clear, not a refusal.
    assert_eq!(
        set_setting(&rows, &id, Some("  "), &mut cfg, &mut global, &writer),
        SettingChange::Reset
    );
    assert_eq!(
        cfg.capability_config_value("web-search-ddg", "max_results"),
        None
    );
    assert_eq!(
        set_setting(
            &rows,
            "set:web-search-ddg/nope",
            Some("1"),
            &mut cfg,
            &mut global,
            &writer
        ),
        SettingChange::NotFound
    );
    assert_eq!(
        set_setting(&rows, "cap:viewer", None, &mut cfg, &mut global, &writer),
        SettingChange::NotFound
    );
}

/// Input a setting refuses leaves what is stored and says why, in the
/// setting's words: no number, zero and a boolean that is neither word.
#[test]
fn a_rejected_input_keeps_the_stored_value_and_says_why() {
    let writer = ConfigWriter::test_sink();
    let mut cfg = Arc::new(Config::default());
    let mut global = Arc::clone(&cfg);
    let rows = build_rows(&cfg, &registry());
    let id = setting_id("web-search-ddg", "max_results");
    let stored = |cfg: &Config| {
        cfg.capability_config_value("web-search-ddg", "max_results")
            .cloned()
    };

    set_setting(&rows, &id, Some("7"), &mut cfg, &mut global, &writer);
    for bad in ["many", "0", "-3", "2.5", "99999999999999999999999"] {
        assert_eq!(
            set_setting(&rows, &id, Some(bad), &mut cfg, &mut global, &writer),
            SettingChange::Rejected(
                "Max results per search must be a whole number from 1.".to_string()
            ),
            "{bad}"
        );
        assert_eq!(stored(&cfg), Some(serde_json::json!(7)), "{bad} kept it");
        assert_eq!(
            global.capability_config_value("web-search-ddg", "max_results"),
            Some(&serde_json::json!(7)),
            "{bad} kept it on disk"
        );
    }

    let headless = setting_id("viewer", "headless");
    assert_eq!(
        set_setting(
            &rows,
            &headless,
            Some("maybe"),
            &mut cfg,
            &mut global,
            &writer
        ),
        SettingChange::Rejected("Headless must be true or false.".to_string())
    );
    assert_eq!(cfg.capability_config_value("viewer", "headless"), None);
    assert!(!SettingChange::Rejected(String::new()).changed());
    assert!(SettingChange::Set.changed() && SettingChange::Reset.changed());
    assert!(!SettingChange::NotFound.changed());
}

/// A capped setting names its range, above the cap as much as below 1.
#[test]
fn a_capped_setting_names_its_range_when_it_rejects() {
    const CAPPED: &[CapabilitySetting] = &[CapabilitySetting::optional_positive_integer(
        "max_results",
        "Max results per search",
        10,
    )
    .with_max(20)];
    let registry = Registry::new();
    registry.register(|_| Arc::new(Open("search", CAPPED)));
    let writer = ConfigWriter::test_sink();
    let mut cfg = Arc::new(Config::default());
    let mut global = Arc::clone(&cfg);
    let rows = build_rows(&cfg, &registry);
    let id = setting_id("search", "max_results");

    assert_eq!(
        set_setting(&rows, &id, Some("20"), &mut cfg, &mut global, &writer),
        SettingChange::Set
    );
    for bad in ["21", "0", "lots"] {
        assert_eq!(
            set_setting(&rows, &id, Some(bad), &mut cfg, &mut global, &writer),
            SettingChange::Rejected("Max results per search must be between 1 and 20.".to_string()),
            "{bad}"
        );
        assert_eq!(
            cfg.capability_config_value("search", "max_results"),
            Some(&serde_json::json!(20)),
            "{bad} kept it"
        );
    }
}

/// A boolean with no text flips to the other value, its default when unset.
#[test]
fn a_boolean_setting_flips() {
    let writer = ConfigWriter::test_sink();
    let mut cfg = Arc::new(Config::default());
    let mut global = Arc::clone(&cfg);
    let rows = build_rows(&cfg, &registry());
    let id = setting_id("viewer", "headless");
    let headless = |cfg: &Config| {
        cfg.capability_config_value("viewer", "headless")
            .map(ToString::to_string)
    };
    assert!(set_setting(&rows, &id, None, &mut cfg, &mut global, &writer).changed());
    assert_eq!(headless(&cfg).as_deref(), Some("false"));
    assert!(set_setting(&rows, &id, None, &mut cfg, &mut global, &writer).changed());
    assert_eq!(headless(&cfg).as_deref(), Some("true"));
}

/// The fields of a capability's settings: a switch with its default, a
/// secret that is only set or not, a value with its default; the label in
/// sentence case.
#[test]
fn the_setting_fields_describe_each_setting() {
    let mut cfg = Config::default();
    let rows = build_rows(&cfg, &registry());
    let fields = setting_fields(find_capability(&rows, "viewer").unwrap());
    assert_eq!(fields[0].id, "set:viewer/headless");
    assert_eq!(fields[0].key, "headless");
    assert_eq!(fields[0].label, "Headless");
    assert_eq!(fields[0].kind, SettingFieldKind::Boolean { on: true });
    assert_eq!(fields[1].label, "Chrome path");
    assert_eq!(
        fields[1].kind,
        SettingFieldKind::Text {
            stored: None,
            default: "auto-detect".to_string()
        }
    );

    cfg.set_capability_config_str("viewer", "headless", "false");
    cfg.set_capability_config_str("viewer", "chrome", "/usr/bin/chrome");
    cfg.set_capability_config_str("web-search-exa", "api_key", "sk-secret");
    let rows = build_rows(&cfg, &registry());
    let fields = setting_fields(find_capability(&rows, "viewer").unwrap());
    assert_eq!(fields[0].kind, SettingFieldKind::Boolean { on: false });
    assert_eq!(
        fields[1].kind,
        SettingFieldKind::Text {
            stored: Some("/usr/bin/chrome".to_string()),
            default: "auto-detect".to_string()
        }
    );
    let exa = setting_fields(find_capability(&rows, "web-search-exa").unwrap());
    assert_eq!(exa[0].kind, SettingFieldKind::Secret { set: true });
    assert!(!format!("{exa:?}").contains("sk-secret"));
    let ddg = setting_fields(find_capability(&rows, "web-search-ddg").unwrap());
    assert_eq!(ddg.len(), 1);
    assert_eq!(ddg[0].label, "Max results per search");
}

#[test]
fn choosing_a_member_takes_the_slot_and_turns_it_on_only_while_the_slot_is_on() {
    let registry = registry();
    let writer = ConfigWriter::test_sink();
    // The slot is on: the member chosen takes it and is turned on.
    let mut cfg = Arc::new(Config::default());
    let mut global = Arc::clone(&cfg);
    assert!(choose_member(
        WEB_SEARCH,
        "web-search-exa",
        &registry,
        &mut cfg,
        &mut global,
        &writer
    ));
    assert_eq!(
        cfg.capability_slots.get(WEB_SEARCH).map(String::as_str),
        Some("web-search-exa")
    );
    let (members, on) = slot_members(&cfg, &registry, WEB_SEARCH);
    assert!(on);
    assert!(members
        .iter()
        .any(|member| member.chosen && member.id == "web-search-exa"));
    // A name that is no member of the slot changes nothing.
    assert!(!choose_member(
        WEB_SEARCH,
        "memory",
        &registry,
        &mut cfg,
        &mut global,
        &writer
    ));
    // The slot is off: the member is chosen and stays off.
    let mut off = Config::default();
    for id in ["web-search-ddg", "web-search-exa"] {
        off.capabilities.entry(id.to_string()).or_default().enabled = false;
    }
    let (mut cfg, mut global) = (Arc::new(off.clone()), Arc::new(off));
    assert!(choose_member(
        WEB_SEARCH,
        "web-search-exa",
        &registry,
        &mut cfg,
        &mut global,
        &writer
    ));
    assert!(!enabled(&cfg, "web-search-exa"));
    assert_eq!(
        cfg.capability_slots.get(WEB_SEARCH).map(String::as_str),
        Some("web-search-exa")
    );
}

#[test]
fn the_web_search_note_says_where_to_turn_it_on() {
    assert_eq!(
        web_search_note(false, Frontend::App),
        "Web search is off: Settings \u{203a} Capabilities turns it on."
    );
    assert!(web_search_note(true, Frontend::Tui).contains("one provider at a time"));
    assert!(web_search_note(false, Frontend::Tui).contains("the Capabilities tab"));
}

/// io is locked (always loaded), and its sandbox settings are still the
/// user's to set from the page: a locked row means no on/off switch, not no
/// settings. Off is what the io capability then reads.
#[cfg(all(unix, not(lulu_no_sandbox)))]
#[test]
fn the_sandbox_settings_of_the_locked_io_capability_are_set_from_the_page() {
    use capability_io::sandbox;
    let registry = Registry::new();
    registry.register(|_| Arc::new(capability_io::LocalIo::new()));
    let writer = ConfigWriter::test_sink();
    let mut cfg = Arc::new(Config::default());
    let mut global = Arc::clone(&cfg);
    let rows = build_rows(&cfg, &registry);
    let io = find_capability(&rows, sandbox::CAPABILITY).expect("io is listed");
    assert!(io.locked);
    let keys: Vec<&str> = setting_fields(io).iter().map(|field| field.key).collect();
    assert_eq!(
        keys,
        [
            sandbox::SANDBOX,
            sandbox::NETWORK,
            sandbox::SECRETS,
            sandbox::PROCESSES,
            sandbox::WRITABLE
        ]
    );
    assert!(sandbox::Settings::from_config(&cfg).enabled);

    let id = setting_id(sandbox::CAPABILITY, sandbox::SANDBOX);
    assert!(set_setting(&rows, &id, None, &mut cfg, &mut global, &writer).changed());
    assert!(!sandbox::Settings::from_config(&cfg).enabled);
    assert!(!sandbox::Settings::from_config(&global).enabled);

    let id = setting_id(sandbox::CAPABILITY, sandbox::WRITABLE);
    let change = set_setting(
        &rows,
        &id,
        Some("/opt/scratch, ~/notes"),
        &mut cfg,
        &mut global,
        &writer,
    );
    assert!(change.changed());
    let writable = sandbox::Settings::from_config(&cfg).writable;
    assert_eq!(writable[0], PathBuf::from("/opt/scratch"));
    assert!(writable[1].ends_with("notes") && writable[1].is_absolute());
}

/// The plugins' claims, as a plugins capability would give them: each plugin
/// named in the config's `on` list (a capability setting of the stub) is on.
struct Claims;

const CLAIMS: &str = "claims-stub";

fn on_plugins(cfg: &Config) -> Vec<String> {
    cfg.capability_config_str(CLAIMS, "on", "")
        .split(',')
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

impl ToolClaims for Claims {
    fn claims(
        &self,
        cfg: &Config,
        _workspace_dirs: &[PathBuf],
        _storage: Option<&config::StorageDirs>,
    ) -> Vec<capabilities_core::ToolClaim> {
        let on = on_plugins(cfg);
        capabilities_core::decide_claims(["tavily-like", "exa-like"].map(|plugin| {
            capabilities_core::Claimant {
                tool: CanonicalTool::WebSearch,
                plugin: plugin.to_string(),
                description: format!("{plugin} search"),
                on: on.iter().any(|name| name == plugin),
                trusted: true,
                entry: Ok(()),
                keys: capabilities_core::ServerSecrets::of_plugin(
                    plugin,
                    "search",
                    (plugin == "tavily-like").then(|| capabilities_core::SecretFromStore {
                        env: "TAVILY_API_KEY".to_string(),
                        label: "Tavily API key".to_string(),
                        url: Some("https://app.tavily.com".to_string()),
                        optional: false,
                    }),
                ),
            }
        }))
    }

    fn choose(
        &self,
        cfg: &mut Config,
        _workspace_dirs: &[PathBuf],
        _tool: CanonicalTool,
        plugin: Option<&str>,
    ) -> bool {
        cfg.set_capability_config_str(CLAIMS, "on", plugin.unwrap_or(""));
        true
    }
}

struct ClaimsCap;

impl Capability for ClaimsCap {
    fn name(&self) -> &'static str {
        CLAIMS
    }

    fn tool_claims(&self) -> Option<Arc<dyn ToolClaims>> {
        Some(Arc::new(Claims))
    }
}

fn registry_with_claims() -> Registry {
    let registry = registry();
    registry.register(|_| Arc::new(ClaimsCap));
    registry
}

/// The chooser lists the slot's providers, then each plugin that claims
/// `web_search`; an owner is the one chosen and web search is on.
#[test]
fn the_web_search_choices_add_the_claiming_plugins_and_an_owner_is_chosen() {
    let registry = registry_with_claims();
    let mut cfg = Config::default();
    let (members, on) = web_search_members(&cfg, &registry, &[]);
    let ids: Vec<&str> = members.iter().map(|member| member.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "web-search-ddg",
            "web-search-exa",
            "plugin:tavily-like",
            "plugin:exa-like"
        ]
    );
    assert!(on && members[0].chosen, "no owner: the slot's pick");
    assert_eq!(members[2].aside(), "plugin · off");
    // A plugin whose alias server declares a key has settings for ctrl+e;
    // one that declares none, and a provider of the slot, do not use these.
    assert!(members[2].has_settings && members[2].keys.is_some());
    assert!(!members[3].has_settings && members[3].keys.is_none());
    assert_eq!(
        members[2].keys.as_ref().map(|keys| keys.server.as_str()),
        Some("tavily-like/search")
    );
    assert_eq!(members[2].plugin(), Some("tavily-like"));
    assert_eq!(web_search_no_plugin(&members), None);

    cfg.set_capability_config_str(CLAIMS, "on", "tavily-like");
    for id in ["web-search-ddg", "web-search-exa"] {
        cfg.capabilities.entry(id.into()).or_default().enabled = false;
    }
    let (members, on) = web_search_members(&cfg, &registry, &[]);
    assert!(on, "a plugin owns the name: web search is on");
    let chosen: Vec<&str> = members
        .iter()
        .filter(|member| member.chosen)
        .map(|member| member.id.as_str())
        .collect();
    assert_eq!(chosen, ["plugin:tavily-like"]);
    assert_eq!(members[2].aside(), "plugin");
    assert_eq!(
        web_search_member_named(&members, "TAVILY-LIKE").map(|m| m.id.as_str()),
        Some("plugin:tavily-like")
    );
    assert_eq!(
        web_search_member_named(&members, "duckduckgo").map(|m| m.id.as_str()),
        Some("web-search-ddg")
    );
}

/// `enter` on a plugin hands the choice to the claims; on a provider it takes
/// the slot and turns every claimant off.
#[test]
fn choosing_a_plugin_or_a_provider_switches_the_claimants() {
    let registry = registry_with_claims();
    let writer = ConfigWriter::test_sink();
    let mut cfg = Arc::new(Config::default());
    let mut global = Arc::clone(&cfg);
    assert!(choose_web_search(
        "plugin:exa-like",
        &registry,
        &[],
        &mut cfg,
        &mut global,
        &writer
    ));
    assert_eq!(on_plugins(&cfg), ["exa-like"]);
    assert_eq!(on_plugins(&global), ["exa-like"], "saved");
    assert!(choose_web_search(
        "web-search-exa",
        &registry,
        &[],
        &mut cfg,
        &mut global,
        &writer
    ));
    assert!(on_plugins(&cfg).is_empty(), "every claimant off");
    assert_eq!(
        cfg.capability_slots.get(WEB_SEARCH).map(String::as_str),
        Some("web-search-exa")
    );
    assert!(!choose_web_search(
        "memory",
        &registry,
        &[],
        &mut cfg,
        &mut global,
        &writer
    ));
}

/// With no plugin that claims `web_search`, the chooser says so plainly and
/// names the command that adds one.
#[test]
fn with_no_search_plugin_the_chooser_says_so_and_how_to_add_one() {
    let (members, _) = web_search_members(&Config::default(), &registry(), &[]);
    let words = web_search_no_plugin(&members).unwrap();
    assert!(
        words.starts_with("No web search plugin is installed."),
        "{words}"
    );
    assert!(
        words.contains("`lulu plugin add lulu-duckduckgo`"),
        "{words}"
    );
    assert!(
        web_search_no_plugin(&[]).is_some(),
        "with no choice at all too"
    );
}
