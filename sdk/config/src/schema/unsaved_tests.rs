//! The eleven fields of a `Config` that are never saved: a saved document's
//! bytes and its `Debug` text do not show them, a reload carries the ones it
//! should, a save settles the ones it should, and a clone keeps them all.

use std::collections::BTreeSet;
use std::path::PathBuf;

use model::ProviderName;
use secrecy::SecretString;

use super::{Config, KeysInForce, SessionChanges};
use crate::credentials::KeyRefusal;
use crate::loader::Removal;

/// Every key a saved document can hold, each with a value: one provider, one
/// entry in each map, so the saved order is the map's.
const EVERY_SAVED_KEY: &str = "\
model:
  provider: Groq
  id: llama-3
profile: claude
key_store: env
providers:
  Groq:
    protocol: openai-compatible
    has_keyring_secret: true
    api_key_env: GROQ_KEY
    base_url: https://api.groq.com/openai/v1
    allow_insecure_http: false
    constrain_tools: true
    models:
      llama-3:
        temperature: 0.5
logger:
  enabled: true
  level: debug
  retention_days: 7
  capture_raw_streams: true
telemetry:
  enabled: true
  endpoint: http://127.0.0.1:5000/v1/traces
  experiment_id: '0'
  capture_payloads: false
ui:
  theme: dark
  diff_palette: standard
app:
  editor: code
  notifications: false
  sound: true
agent:
  max_iterations: 40
capabilities_active: true
capabilities:
  io-local:
    enabled: false
    configurations:
      depth: 2
capability_slots:
  io: io-local
tools:
  web_search:
    enabled: false
instructions: Be brief.
system_prompt: You are lulu.
projects:
- name: lulu
  folders:
  - /work/lulu
  guides: all
";

/// What a save writes of [`EVERY_SAVED_KEY`]: `instructions` and
/// `system_prompt` are the file's own (here none), whatever the document holds.
const SAVED_BYTES: &str = "\
model:
  provider: Groq
  id: llama-3
profile: claude
key_store: env
providers:
  Groq:
    protocol: openai-compatible
    has_keyring_secret: true
    api_key_env: GROQ_KEY
    base_url: https://api.groq.com/openai/v1
    allow_insecure_http: false
    constrain_tools: true
    models:
      llama-3:
        temperature: 0.5
logger:
  enabled: true
  level: debug
  retention_days: 7
  capture_raw_streams: true
telemetry:
  enabled: true
  endpoint: http://127.0.0.1:5000/v1/traces
  experiment_id: '0'
  capture_payloads: false
ui:
  theme: dark
  diff_palette: standard
app:
  editor: code
  notifications: false
  sound: true
agent:
  max_iterations: 40
capabilities_active: true
capabilities:
  io-local:
    enabled: false
    configurations:
      depth: 2
capability_slots:
  io: io-local
tools:
  web_search:
    enabled: false
instructions: null
system_prompt: null
projects:
- name: lulu
  folders:
  - /work/lulu
  guides: all
";

fn named(name: &str) -> ProviderName {
    ProviderName::new(name).unwrap()
}

/// `cfg` with every field that is never saved set to something other than
/// its default.
fn with_every_unsaved_field(mut cfg: Config) -> Config {
    cfg.held_keys
        .resolved_keys
        .insert(named("Groq"), SecretString::from("sk-held".to_string()));
    cfg.held_keys
        .refused_keys
        .insert(named("Old"), KeyRefusal::OtherAddress);
    cfg.held_keys.keyring_unavailable = true;
    cfg.held_keys.keyring_service = Some("lulu-coding-agent-test".to_string());
    cfg.keys_in_force = Some(KeysInForce::Env { by_variable: true });
    cfg.save_base
        .changed_this_session
        .entered
        .insert(named("Groq"));
    cfg.save_base.changed_this_session.key_store = true;
    cfg.save_base.providers_in_file = Some(BTreeSet::from([named("Groq")]));
    cfg.save_base.providers_deleted_elsewhere = BTreeSet::from([named("Gone")]);
    cfg.from_project.model_in_project_config = true;
    cfg.from_project.project_forbidden_tools = BTreeSet::from(["web_search".to_string()]);
    cfg.from_project.project_instructions = Some("Use tabs.".to_string());
    cfg
}

/// The eleven fields, one line each, a held key by its name only.
fn unsaved(cfg: &Config) -> String {
    [
        format!(
            "resolved_keys {:?}",
            cfg.held_keys.resolved_keys.keys().collect::<Vec<_>>()
        ),
        format!("refused_keys {:?}", cfg.held_keys.refused_keys),
        format!(
            "keyring_unavailable {:?}",
            cfg.held_keys.keyring_unavailable
        ),
        format!("keyring_service {:?}", cfg.held_keys.keyring_service),
        format!("keys_in_force {:?}", cfg.keys_in_force),
        format!(
            "changed_this_session {:?}",
            cfg.save_base.changed_this_session
        ),
        format!("providers_in_file {:?}", cfg.save_base.providers_in_file),
        format!(
            "providers_deleted_elsewhere {:?}",
            cfg.save_base.providers_deleted_elsewhere
        ),
        format!(
            "model_in_project_config {:?}",
            cfg.from_project.model_in_project_config
        ),
        format!(
            "project_forbidden_tools {:?}",
            cfg.from_project.project_forbidden_tools
        ),
        format!(
            "project_instructions {:?}",
            cfg.from_project.project_instructions
        ),
    ]
    .join("\n")
}

/// A folder of its own, removed when the test ends.
struct Folder(PathBuf);

impl Folder {
    fn new(tag: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since_epoch| since_epoch.as_nanos());
        let dir =
            std::env::temp_dir().join(format!("lulu-unsaved-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("config.yaml")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// A document with every saved key is saved as the same bytes with every
/// unsaved field set and with none, and those bytes load back to a document
/// that saves them again.
#[test]
fn a_saved_document_holds_every_saved_key_and_no_unsaved_field() {
    let loaded: Config = serde_yaml::from_str(EVERY_SAVED_KEY).unwrap();
    let (bare, full) = (Folder::new("bare"), Folder::new("full"));
    crate::save_config_to_path(&bare.file(), &loaded).unwrap();
    crate::save_config_to_path(&full.file(), &with_every_unsaved_field(loaded)).unwrap();
    let saved = std::fs::read_to_string(full.file()).unwrap();
    assert_eq!(saved, std::fs::read_to_string(bare.file()).unwrap());
    assert_eq!(saved, SAVED_BYTES);
    let again = crate::read_config_file(&full.file()).unwrap();
    assert_eq!(serde_yaml::to_string(&again).unwrap(), saved);
}

/// `Debug` is written by hand: it names the held keys' providers and the
/// project's instructions, and shows no other unsaved field.
#[test]
fn the_debug_text_names_held_keys_and_the_projects_instructions_only() {
    let loaded: Config = serde_yaml::from_str(EVERY_SAVED_KEY).unwrap();
    let cfg = with_every_unsaved_field(loaded);
    assert_eq!(
        format!("{cfg:?}"),
        "Config { model: Some(ModelRef { provider: \"Groq\", id: \"llama-3\" }), \
        profile: Some(\"claude\"), key_store: Some(\"env\"), \
        providers: {\"Groq\": ProviderConfig { protocol: Some(OpenAi), \
        has_keyring_secret: true, api_key_env: Some(\"GROQ_KEY\"), project_api_key_env: None, \
        in_project_config: false, base_url: Some(\"https://api.groq.com/openai/v1\"), \
        allow_insecure_http: Some(false), engine: None, effort_levels: None, \
        stream_watchdog: None, constrain_tools: Some(true), extra_body: None, \
        models: {\"llama-3\": ModelSettings { temperature: Some(0.5), max_tokens: None, \
        top_p: None, top_k: None, seed: None, stop_sequences: None, presence_penalty: None, \
        frequency_penalty: None, context_window: None, reasoning_budget: None, \
        stream_watchdog: None }}, key_withheld: None }}, resolved_keys: [\"Groq\"], \
        logger: LoggerSettings { enabled: Some(true), level: Some(\"debug\"), \
        retention_days: Some(7), capture_raw_streams: Some(true) }, \
        telemetry: TelemetrySettings { enabled: Some(true), \
        endpoint: Some(\"http://127.0.0.1:5000/v1/traces\"), experiment_id: Some(\"0\"), \
        capture_payloads: Some(false) }, ui: UiSettings { theme: Some(Dark), \
        diff_palette: Some(Standard) }, app: AppSettings { editor: Some(\"code\"), \
        notifications: Some(false), sound: Some(true), appearance: None }, \
        agent: AgentSettings { max_iterations: Some(40) }, capabilities_active: Some(true), \
        capabilities: {\"io-local\": CapabilityEntry { enabled: false, \
        configurations: {\"depth\": Number(2)} }}, capability_slots: {\"io\": \"io-local\"}, \
        tools: {\"web_search\": ToolSwitch { enabled: false }}, \
        instructions: Some(\"Be brief.\"), system_prompt: Some(\"You are lulu.\"), \
        project_instructions: Some(\"Use tabs.\"), projects: [ProjectConfig { name: \"lulu\", \
        folders: [\"/work/lulu\"], guides: Some(All) }] }"
    );
}

/// A reload carries the keys, the keyring's state, its service and where keys
/// are kept from the document it replaces, and nothing else unsaved; a key
/// whose provider `keep` refuses stays behind.
#[test]
fn a_reload_carries_the_keys_and_the_keyrings_state_only() {
    let loaded: Config = serde_yaml::from_str(EVERY_SAVED_KEY).unwrap();
    let old_cfg = with_every_unsaved_field(loaded.clone());

    let mut reloaded = loaded.clone();
    reloaded.carry_keys_from(&old_cfg);
    assert_eq!(
        unsaved(&reloaded),
        "resolved_keys [\"Groq\"]\n\
        refused_keys {}\n\
        keyring_unavailable true\n\
        keyring_service Some(\"lulu-coding-agent-test\")\n\
        keys_in_force Some(Env { by_variable: true })\n\
        changed_this_session SessionChanges { key_marks: {}, entered: {}, \
        removed_providers: {}, key_store: false }\n\
        providers_in_file None\n\
        providers_deleted_elsewhere {}\n\
        model_in_project_config false\n\
        project_forbidden_tools {}\n\
        project_instructions None"
    );

    let mut refused = loaded.clone();
    refused.carry_keys_where(&old_cfg, |name| name.as_str() != "Groq");
    assert_eq!(
        unsaved(&refused),
        "resolved_keys []\n\
        refused_keys {}\n\
        keyring_unavailable true\n\
        keyring_service Some(\"lulu-coding-agent-test\")\n\
        keys_in_force Some(Env { by_variable: true })\n\
        changed_this_session SessionChanges { key_marks: {}, entered: {}, \
        removed_providers: {}, key_store: false }\n\
        providers_in_file None\n\
        providers_deleted_elsewhere {}\n\
        model_in_project_config false\n\
        project_forbidden_tools {}\n\
        project_instructions None"
    );

    // What the new document has already is its own.
    let mut own = with_every_unsaved_field(loaded);
    own.held_keys.keyring_service = Some("own-service".to_string());
    own.keys_in_force = None;
    own.held_keys.keyring_unavailable = false;
    own.carry_keys_from(&Config::default());
    assert_eq!(
        unsaved(&own),
        "resolved_keys [\"Groq\"]\n\
        refused_keys {\"Old\": OtherAddress}\n\
        keyring_unavailable false\n\
        keyring_service Some(\"own-service\")\n\
        keys_in_force None\n\
        changed_this_session SessionChanges { key_marks: {}, entered: {\"Groq\"}, \
        removed_providers: {}, key_store: true }\n\
        providers_in_file Some({\"Groq\"})\n\
        providers_deleted_elsewhere {\"Gone\"}\n\
        model_in_project_config true\n\
        project_forbidden_tools {\"web_search\"}\n\
        project_instructions Some(\"Use tabs.\")"
    );
}

/// A save settles the document: each kind of change a save acts on ends, the
/// providers the file has are remembered, and one another process deleted
/// stays deleted; the other unsaved fields stay as they were.
#[test]
fn a_save_settles_what_it_acted_on() {
    let folder = Folder::new("settle");
    let mut first: Config = serde_yaml::from_str(EVERY_SAVED_KEY).unwrap();
    first.add_provider(
        named("Gone"),
        super::ProviderConfig {
            protocol: Some(model::BackendProtocol::OpenAi),
            base_url: Some("http://localhost:2/v1".to_string()),
            ..super::ProviderConfig::default()
        },
    );
    crate::save_config_to_path(&folder.file(), &first).unwrap();
    let mut mine = crate::read_config_file(&folder.file()).unwrap();
    let mut other = crate::read_config_file(&folder.file()).unwrap();
    other.remove_provider(&named("Gone"));
    crate::save_config_to_path(&folder.file(), &other).unwrap();

    // Every unsaved field set but the three a save reads: the base as loaded.
    let base = (
        mine.save_base.providers_in_file.clone(),
        mine.save_base.providers_deleted_elsewhere.clone(),
    );
    mine = with_every_unsaved_field(mine);
    (
        mine.save_base.providers_in_file,
        mine.save_base.providers_deleted_elsewhere,
    ) = base;
    mine.save_base.changed_this_session = SessionChanges::default();
    mine.apply_key_change(
        &named("Groq"),
        Some(SecretString::from("sk-new".to_string())),
    );
    mine.claim_key_mark(&named("Groq"));
    mine.add_provider(named("Made"), super::ProviderConfig::default());
    mine.remove_provider(&named("Made"));
    mine.set_key_store(super::KeyStore::Keyring);
    assert_eq!(
        unsaved(&mine),
        "resolved_keys [\"Groq\"]\n\
        refused_keys {\"Old\": OtherAddress}\n\
        keyring_unavailable true\n\
        keyring_service Some(\"lulu-coding-agent-test\")\n\
        keys_in_force Some(Env { by_variable: true })\n\
        changed_this_session SessionChanges { key_marks: {\"Groq\": {Address { \
        base_url: Some(\"https://api.groq.com/openai/v1\"), protocol: Some(OpenAi) }}, \
        \"Made\": {Address { base_url: None, protocol: None }}}, \
        entered: {\"Groq\", \"Made\"}, removed_providers: {\"Made\"}, key_store: true }\n\
        providers_in_file Some({\"Gone\", \"Groq\"})\n\
        providers_deleted_elsewhere {}\n\
        model_in_project_config true\n\
        project_forbidden_tools {\"web_search\"}\n\
        project_instructions Some(\"Use tabs.\")"
    );

    let settlement =
        crate::save_config_to_path_settling(&folder.file(), &mine, Removal::NONE).unwrap();
    mine.settle(&settlement);
    assert_eq!(
        mine.save_base.changed_this_session,
        SessionChanges::default()
    );
    assert_eq!(
        unsaved(&mine),
        "resolved_keys [\"Groq\"]\n\
        refused_keys {\"Old\": OtherAddress}\n\
        keyring_unavailable true\n\
        keyring_service Some(\"lulu-coding-agent-test\")\n\
        keys_in_force Some(Env { by_variable: true })\n\
        changed_this_session SessionChanges { key_marks: {}, entered: {}, \
        removed_providers: {}, key_store: false }\n\
        providers_in_file Some({\"Gone\", \"Groq\"})\n\
        providers_deleted_elsewhere {\"Gone\"}\n\
        model_in_project_config true\n\
        project_forbidden_tools {\"web_search\"}\n\
        project_instructions Some(\"Use tabs.\")"
    );
}

/// A clone keeps every unsaved field.
#[test]
fn a_clone_keeps_every_unsaved_field() {
    let loaded: Config = serde_yaml::from_str(EVERY_SAVED_KEY).unwrap();
    let cfg = with_every_unsaved_field(loaded);
    assert_eq!(unsaved(&cfg.clone()), unsaved(&cfg));
    assert_eq!(
        unsaved(&cfg),
        "resolved_keys [\"Groq\"]\n\
        refused_keys {\"Old\": OtherAddress}\n\
        keyring_unavailable true\n\
        keyring_service Some(\"lulu-coding-agent-test\")\n\
        keys_in_force Some(Env { by_variable: true })\n\
        changed_this_session SessionChanges { key_marks: {}, entered: {\"Groq\"}, \
        removed_providers: {}, key_store: true }\n\
        providers_in_file Some({\"Groq\"})\n\
        providers_deleted_elsewhere {\"Gone\"}\n\
        model_in_project_config true\n\
        project_forbidden_tools {\"web_search\"}\n\
        project_instructions Some(\"Use tabs.\")"
    );
}
