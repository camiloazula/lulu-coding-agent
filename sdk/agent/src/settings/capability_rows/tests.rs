use std::path::PathBuf;

use capabilities_core::{CanonicalTool, Provided, ToolClaims};

use super::*;

struct Backend(&'static str, &'static [CapabilitySetting]);

impl Capability for Backend {
    fn name(&self) -> &'static str {
        self.0
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Slot("store")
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
    registry.register(|_| Arc::new(Backend("store-a", KEYLESS)));
    registry.register(|_| Arc::new(Backend("store-b", KEYED)));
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
            CapabilityRow::Group { slot, .. } => format!("group {slot}"),
            CapabilityRow::Capability { level, capability } => format!("{level} {}", capability.id),
        })
        .collect();
    let position = |what: &str| shape.iter().position(|entry| entry == what).unwrap();
    assert!(position("group store") < position("1 store-a"));
    assert_eq!(position("1 store-a") + 1, position("1 store-b"));
    assert!(shape.contains(&"0 memory".to_string()));
    assert!(shape.contains(&"0 viewer".to_string()));
    assert_eq!(slot_label("web-store"), "web store");
}

#[test]
fn a_mandatory_capability_is_locked_and_a_slot_of_them_is_locked() {
    let rows = build_rows(&Config::default(), &registry());
    let memory = find_capability(&rows, "memory").unwrap();
    assert!(memory.locked);
    let Some(CapabilityRow::Group { state, .. }) = rows
        .iter()
        .find(|row| matches!(row, CapabilityRow::Group { .. }))
    else {
        panic!("no group: {rows:#?}");
    };
    assert_eq!(*state, GroupState::Enabled);
}

#[test]
fn a_secret_is_held_only_as_set() {
    let mut cfg = Config::default();
    cfg.set_capability_config_str("store-b", "api_key", "sk-secret");
    let rows = build_rows(&cfg, &registry());
    let exa = find_capability(&rows, "store-b").unwrap();
    assert_eq!(exa.values[0].as_deref(), Some(SECRET_SET));
    assert!(!format!("{rows:?}").contains("sk-secret"));
}

#[test]
fn row_ids_name_what_they_are_about() {
    assert_eq!(cap_id("viewer"), "cap:viewer");
    assert_eq!(slot_id("store"), "slot:store");
    let id = setting_id("store-b", "api_key");
    assert_eq!(id, "set:store-b/api_key");
    assert_eq!(setting_of(&id), Some(("store-b", "api_key")));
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
        chosen.set_capability_slot("store", "store-b");
        Arc::new(chosen)
    };
    let rows = build_rows(&cfg, &registry());
    assert!(toggle_slot(&rows, "store", &mut cfg, &mut global, &writer));
    assert!(!enabled(&cfg, "store-a") && !enabled(&cfg, "store-b"));
    let rows = build_rows(&cfg, &registry());
    assert!(toggle_slot(&rows, "store", &mut cfg, &mut global, &writer));
    assert!(enabled(&cfg, "store-a") && enabled(&cfg, "store-b"));
    assert!(!toggle_slot(&rows, "io", &mut cfg, &mut global, &writer));
}

#[test]
fn a_setting_is_saved_normalized_or_reset() {
    let writer = ConfigWriter::test_sink();
    let mut cfg = Arc::new(Config::default());
    let mut global = Arc::clone(&cfg);
    let rows = build_rows(&cfg, &registry());
    let id = setting_id("store-a", "max_results");

    assert_eq!(
        set_setting(&rows, &id, Some(" 15 "), &mut cfg, &mut global, &writer),
        SettingChange::Set
    );
    assert_eq!(
        cfg.capability_config_value("store-a", "max_results"),
        Some(&serde_json::json!(15))
    );
    // Empty input is a deliberate clear, not a refusal.
    assert_eq!(
        set_setting(&rows, &id, Some("  "), &mut cfg, &mut global, &writer),
        SettingChange::Reset
    );
    assert_eq!(cfg.capability_config_value("store-a", "max_results"), None);
    assert_eq!(
        set_setting(
            &rows,
            "set:store-c/nope",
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
    let id = setting_id("store-a", "max_results");
    let stored = |cfg: &Config| {
        cfg.capability_config_value("store-a", "max_results")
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
            global.capability_config_value("store-a", "max_results"),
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
    cfg.set_capability_config_str("store-b", "api_key", "sk-secret");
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
    let exa = setting_fields(find_capability(&rows, "store-b").unwrap());
    assert_eq!(exa[0].kind, SettingFieldKind::Secret { set: true });
    assert!(!format!("{exa:?}").contains("sk-secret"));
    let ddg = setting_fields(find_capability(&rows, "store-a").unwrap());
    assert_eq!(ddg.len(), 1);
    assert_eq!(ddg[0].label, "Max results per search");
}

#[test]
fn the_web_search_note_appears_only_while_a_plugin_serves_it() {
    assert!(web_search_note(true)
        .unwrap()
        .contains("one plugin at a time"));
    assert_eq!(web_search_note(false), None);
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
            sandbox::WRITABLE,
            sandbox::FOREGROUND_SECS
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
        capabilities_core::decide_claims(["keyed-like", "plain-like"].map(|plugin| {
            capabilities_core::Claimant {
                tool: CanonicalTool::WebSearch,
                plugin: plugin.to_string(),
                description: format!("{plugin} search"),
                on: on.iter().any(|name| name == plugin),
                trusted: true,
                refused: None,
                keys: capabilities_core::ServerSecrets::of_plugin(
                    plugin,
                    "search",
                    (plugin == "keyed-like").then(|| capabilities_core::SecretFromStore {
                        env: "SEARCH_API_KEY".to_string(),
                        label: "Search API key".to_string(),
                        url: Some("https://keys.example.com".to_string()),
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

    fn provide(&self, out: &mut Provided) {
        out.provide::<dyn ToolClaims>(Arc::new(Claims));
    }
}

fn registry_with_claims() -> Registry {
    let registry = registry();
    registry.register(|_| Arc::new(ClaimsCap));
    registry
}

/// The chooser lists each plugin that claims `web_search`; an owner is the one
/// chosen and web search is on.
#[test]
fn the_web_search_choices_are_the_claiming_plugins_and_an_owner_is_chosen() {
    let registry = registry_with_claims();
    let mut cfg = Config::default();
    let (members, on) = web_search_members(&cfg, &registry, &[]);
    let ids: Vec<&str> = members.iter().map(|member| member.id.as_str()).collect();
    assert_eq!(ids, ["plugin:keyed-like", "plugin:plain-like"]);
    assert!(!on, "no owner: web search is off");
    assert!(members.iter().all(|member| !member.chosen));
    assert_eq!(members[0].aside(), "plugin · off");
    // A plugin whose alias server declares a key has settings for ctrl+e;
    // one that declares none does not.
    assert!(members[0].has_settings && members[0].keys.is_some());
    assert!(!members[1].has_settings && members[1].keys.is_none());
    assert_eq!(
        members[0].keys.as_ref().map(|keys| keys.server.as_str()),
        Some("keyed-like/search")
    );
    assert_eq!(members[0].plugin(), Some("keyed-like"));
    assert_eq!(web_search_no_plugin(&members), None);

    cfg.set_capability_config_str(CLAIMS, "on", "keyed-like");
    let (members, on) = web_search_members(&cfg, &registry, &[]);
    assert!(on, "a plugin owns the name: web search is on");
    let chosen: Vec<&str> = members
        .iter()
        .filter(|member| member.chosen)
        .map(|member| member.id.as_str())
        .collect();
    assert_eq!(chosen, ["plugin:keyed-like"]);
    assert_eq!(members[0].aside(), "plugin");
    assert_eq!(
        web_search_member_named(&members, "KEYED-LIKE")
            .map(|found_member| found_member.id.as_str()),
        Some("plugin:keyed-like")
    );
    assert!(web_search_member_named(&members, "store-a").is_none());
}

/// `enter` on a plugin hands the choice to the claims; anything that is not a
/// plugin member is no choice.
#[test]
fn choosing_a_plugin_switches_the_claimants() {
    let registry = registry_with_claims();
    let writer = ConfigWriter::test_sink();
    let mut cfg = Arc::new(Config::default());
    let mut global = Arc::clone(&cfg);
    assert!(choose_web_search(
        "plugin:plain-like",
        &registry,
        &[],
        &mut cfg,
        &mut global,
        &writer
    ));
    assert_eq!(on_plugins(&cfg), ["plain-like"]);
    assert_eq!(on_plugins(&global), ["plain-like"], "saved");
    for no_choice in ["memory", "store-b"] {
        assert!(!choose_web_search(
            no_choice,
            &registry,
            &[],
            &mut cfg,
            &mut global,
            &writer
        ));
    }
    assert_eq!(on_plugins(&cfg), ["plain-like"], "nothing changed");
}

/// With no plugin that claims `web_search`, the chooser says so plainly and
/// names the command that adds one.
#[test]
fn with_no_search_plugin_the_chooser_says_so_and_how_to_add_one() {
    let (members, on) = web_search_members(&Config::default(), &registry(), &[]);
    assert!(members.is_empty() && !on, "no claims provider at all");
    let words = web_search_no_plugin(&members).unwrap();
    assert!(
        words.starts_with("Lulu has no web search of its own. Add a plugin with"),
        "{words}"
    );
    assert!(words.contains("`lulu plugin add lulu-tavily`"), "{words}");
}

/// Claims on no canonical name, from a capability registered after
/// [`ClaimsCap`].
struct NoClaimsCap;

struct NoClaims;

impl ToolClaims for NoClaims {
    fn claims(
        &self,
        _cfg: &Config,
        _workspace_dirs: &[PathBuf],
        _storage: Option<&config::StorageDirs>,
    ) -> Vec<capabilities_core::ToolClaim> {
        Vec::new()
    }

    fn choose(
        &self,
        _cfg: &mut Config,
        _workspace_dirs: &[PathBuf],
        _tool: CanonicalTool,
        _plugin: Option<&str>,
    ) -> bool {
        false
    }
}

impl Capability for NoClaimsCap {
    fn name(&self) -> &'static str {
        "no-claims-stub"
    }

    fn provide(&self, out: &mut Provided) {
        out.provide::<dyn ToolClaims>(Arc::new(NoClaims));
    }
}

/// The chooser reads the claims of the first loaded capability that offers
/// them: one the config switches off is passed over, for listing and for
/// choosing, as the bundle passes it over.
#[test]
fn the_web_search_chooser_reads_claims_off_a_loaded_capability_only() {
    let registry = registry_with_claims();
    registry.register(|_| Arc::new(NoClaimsCap));
    let mut cfg = Config::default();
    cfg.capabilities
        .entry(CLAIMS.to_string())
        .or_default()
        .enabled = false;
    let (members, on) = web_search_members(&cfg, &registry, &[]);
    let ids: Vec<&str> = members.iter().map(|member| member.id.as_str()).collect();
    assert!(
        ids.is_empty(),
        "the switched-off capability's claims: {ids:?}"
    );
    assert!(!on);
    assert!(
        !apply_web_search_choice(&mut cfg, &registry, &[], "plugin:keyed-like"),
        "the switched-off capability chooses nothing"
    );
    assert_eq!(on_plugins(&cfg), Vec::<String>::new());
}
