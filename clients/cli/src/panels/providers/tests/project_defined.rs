//! Providers tab tests of a project-defined provider: its withheld key, address and key's mark.

use super::*;

/// A tab where Groq exists only in the merged view (a project file defines it
/// and its address): the user's own config has no section for it, and no key
/// is held.
fn project_only_groq() -> Setup {
    let mut cfg = config(None);
    cfg.set_resolved_key(&name("Groq"), None);
    cfg.providers
        .get_mut(&name("Groq"))
        .unwrap()
        .has_keyring_secret = false;
    let mut setup = Setup::new(cfg);
    let mut global = (*setup.global).clone();
    global.providers.remove(&name("Groq"));
    setup.global = Arc::new(global);
    setup
}

/// A variable named for a provider only the PROJECT gives an address is saved
/// in the user's file and withheld in this session, as the next start will do:
/// the route test decides, the row keeps the saved name and says it is not used
/// here. A provider the user's own file has takes it at once.
#[test]
fn a_variable_for_a_project_defined_provider_is_withheld_not_dropped() {
    let mut setup = project_only_groq();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let action = setup.edit("api-key-env", "LULU_TEST_KEY_NEVER_SET");
    assert!(matches!(action, PanelAction::ReloadConfig), "{action:?}");
    assert_eq!(
        setup.on_disk().providers[&name("Groq")]
            .api_key_env
            .as_deref(),
        Some("LULU_TEST_KEY_NEVER_SET"),
        "saved in the user's file"
    );
    assert_eq!(
        setup
            .cfg
            .key_withheld(&name("Groq"))
            .map(|warning| &warning.changed[..]),
        Some(&["base_url"][..]),
        "withheld in the merged view, as the loader will at the next start"
    );
    let row = setup.row("api-key-env");
    assert_eq!(
        row.kind,
        RowKind::Value {
            value: Some("LULU_TEST_KEY_NEVER_SET".to_string()),
            unset: "not set".to_string()
        },
        "the saved name is shown"
    );
    assert!(
        row.detail.contains("Not used in this project"),
        "{}",
        row.detail
    );

    // A provider the user's own file has takes it at once.
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Local Ollama");
    setup.press(KeyCode::Enter);
    setup.edit("api-key-env", "LULU_TEST_KEY_NEVER_SET");
    assert_eq!(
        setup.cfg.providers[&name("Local Ollama")]
            .api_key_env
            .as_deref(),
        Some("LULU_TEST_KEY_NEVER_SET")
    );
    assert!(setup.cfg.key_withheld(&name("Local Ollama")).is_none());
}

/// Any other edit gives the user's file a section for a project-defined
/// provider (it takes the protocol along), without the address: a file having
/// a section is not the test, the route is. A variable typed after such an edit
/// is still withheld, or its value would go as the bearer token to the
/// project's address for the rest of the session.
#[test]
fn a_variable_after_another_edit_is_still_withheld_for_a_project_defined_provider() {
    let mut setup = project_only_groq();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.focus("strict-tools");
    setup.press(KeyCode::Enter);
    assert!(
        setup.global.providers.contains_key(&name("Groq")),
        "the edit gave the user's file a section"
    );
    setup.edit("api-key-env", "LULU_TEST_KEY_NEVER_SET");
    assert!(setup.cfg.key_withheld(&name("Groq")).is_some());
}

/// A key typed for a provider whose address only a project file gives is NOT
/// stored: the keyring would bind it to the user's own file, which has no
/// address for it, and outside this project it would go to the protocol's
/// cloud. The person is told to set the address in their own config first;
/// nothing is written and nothing is sent.
#[test]
fn a_key_typed_for_a_project_defined_provider_is_refused_until_the_address_is_set() {
    let mut setup = project_only_groq();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let action = setup.edit_raw("api-key", "sk-typed-CANARY");
    let PanelAction::Message(text) = action else {
        panic!("a message, not a key write: {action:?}");
    };
    assert!(
        text.starts_with("Set the Base URL here first: this provider's address comes from "),
        "{text}"
    );
    assert!(
        text.contains("project config") && !text.contains("CANARY"),
        "{text}"
    );
    assert!(setup.cfg.api_key(&name("Groq")).is_none());
    // The fixture's own entry is all the keyring has: the typed key reached it not.
    assert_eq!(
        setup.stored_key("Groq").as_deref(),
        Some("sk-groq"),
        "nothing reached the keyring"
    );
    assert!(
        !setup.on_disk().providers.contains_key(&name("Groq"))
            || !setup.on_disk().providers[&name("Groq")].has_keyring_secret
    );
}

/// The same when a project overrides the address of a provider the user's own
/// file has: the form shows the project's address, the key would be for the
/// file's.
#[test]
fn a_key_typed_for_a_provider_a_project_moved_is_refused() {
    let mut setup = moved_by_project();
    setup.writer.credentials().delete("provider:Groq").unwrap();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit_raw("api-key", "sk-typed") else {
        panic!("a message");
    };
    assert!(
        text.starts_with("Set the Base URL here first")
            && text.contains("/work/repo/.lulu/config.yaml"),
        "{text}"
    );
    assert!(setup
        .writer
        .credentials()
        .get("provider:Groq")
        .unwrap()
        .is_none());
}

/// The mark follows every edit, not only a key or a variable: a project-defined
/// provider's key is withheld, and the user setting the address in their own
/// config through the form (the advice of the message) frees it in this session,
/// as the next start would; editing something else leaves it withheld. The key
/// typed after the address is set is bound to it.
#[test]
fn setting_the_address_of_a_project_defined_provider_frees_its_key() {
    let mut setup = project_only_groq();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.edit("api-key-env", "LULU_TEST_KEY_NEVER_SET");
    assert!(setup.cfg.key_withheld(&name("Groq")).is_some());

    // Something else: still withheld.
    setup.focus("strict-tools");
    setup.press(KeyCode::Enter);
    assert!(setup.cfg.key_withheld(&name("Groq")).is_some());

    // The project's own address, set in the user's file: the key is theirs.
    setup.edit("base-url", "https://api.groq.com/openai/v1");
    assert!(setup.cfg.key_withheld(&name("Groq")).is_none());
    // A key typed now is saved, for the address the person sees and the file has.
    setup.edit("api-key", "sk-typed");
    assert_eq!(
        setup.recorded("Groq"),
        (
            Some("https://api.groq.com/openai/v1".to_string()),
            "openai".to_string(),
            "sk-typed".to_string()
        )
    );
    assert!(setup.cfg.api_key(&name("Groq")).is_some());
    // An address typed afterwards is the user's own: nothing is withheld.
    setup.edit("base-url", "https://proxy.example/v1");
    assert!(setup.cfg.key_withheld(&name("Groq")).is_none());
    assert_eq!(
        setup.recorded("Groq").0.as_deref(),
        Some("https://proxy.example/v1"),
        "the key moved with the address"
    );
}

/// A keyless local provider the project defines is withheld by the route test
/// like any other (any edit gives the user's file a section), but there is no
/// key to lose: the key row is not a warning.
#[test]
fn a_keyless_project_defined_provider_gets_no_key_warning() {
    let mut setup = Setup::new(config(None));
    let mut global = (*setup.global).clone();
    global.providers.remove(&name("Local Ollama"));
    setup.global = Arc::new(global);
    setup.focus("provider:Local Ollama");
    setup.press(KeyCode::Enter);
    setup.focus("strict-tools");
    setup.press(KeyCode::Enter);
    assert!(setup.cfg.key_withheld(&name("Local Ollama")).is_some());
    let row = setup.row("api-key");
    assert!(!row.failed, "no key to lose, no warning");
    assert!(
        !row.detail.contains("Not used in this project"),
        "{}",
        row.detail
    );
}

/// A key typed for a provider that is not withheld is plain: no notice.
#[test]
fn a_key_typed_for_a_provider_nobody_changed_says_nothing() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Local Ollama");
    setup.press(KeyCode::Enter);
    let action = setup.edit("api-key", "sk-typed");
    assert!(matches!(action, PanelAction::ReloadConfig), "{action:?}");
    assert!(setup.cfg.api_key(&name("Local Ollama")).is_some());
}

/// Another process created `Y` with a key for its own address after this tab
/// loaded; this tab, stale, creates its own keyless `Y`. The file ends with
/// this tab's address and no mark: the other process's key is never fetched for
/// an address it was not given for.
#[test]
fn a_keyless_create_does_not_take_the_mark_another_process_saved() {
    let mut setup = empty_setup();
    let mut other = Config::default();
    other.add_provider(
        name("Y"),
        agent::config::schema::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            base_url: Some("http://localhost:3/v1".to_string()),
            ..Default::default()
        },
    );
    other.apply_key_change(&name("Y"), Some("sk-other".to_string().into()));
    agent::config::save_config_to_path(&setup.path, &other).expect("the other process saves");

    assert!(matches!(
        setup.create("Y", "http://localhost:2/v1", None),
        PanelAction::ReloadConfigWithMessage(_)
    ));
    let saved = setup.on_disk();
    assert_eq!(
        saved.provider_base_url(&name("Y")).as_deref(),
        Some("http://localhost:2/v1")
    );
    assert!(!saved.providers[&name("Y")].has_keyring_secret);
}

/// The person edits the address or the protocol of a provider that has a key:
/// this tab chose where it points, so the mark stays with its key (the file
/// still holds the old address when the save is made).
#[test]
fn editing_the_address_or_protocol_of_a_provider_with_a_key_keeps_its_mark() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    assert!(matches!(
        setup.edit("base-url", "https://proxy.example/v1"),
        PanelAction::ReloadConfig
    ));
    let saved = setup.on_disk();
    assert_eq!(
        saved.provider_base_url(&name("Groq")).as_deref(),
        Some("https://proxy.example/v1")
    );
    assert!(saved.providers[&name("Groq")].has_keyring_secret);

    // A fresh tab, so the address edit above has claimed nothing here.
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.pick("protocol", "protocol:anthropic-compatible");
    let saved = setup.on_disk();
    assert_eq!(
        saved.protocol_of(&name("Groq")),
        Some(agent::BackendProtocol::Anthropic)
    );
    assert!(saved.providers[&name("Groq")].has_keyring_secret);
}

/// Choosing an engine fills an empty address with its usual one: that is the
/// person pointing the provider somewhere, and its key's mark stays.
#[test]
fn choosing_an_engine_that_fills_the_address_keeps_the_mark() {
    let mut cfg = config(None);
    cfg.providers.get_mut(&name("Groq")).unwrap().base_url = None;
    let mut setup = Setup::new(cfg);
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.pick("engine", "engine:ollama");
    let saved = setup.on_disk();
    assert_eq!(
        saved.provider_base_url(&name("Groq")).as_deref(),
        Some("http://localhost:11434/v1")
    );
    assert!(saved.providers[&name("Groq")].has_keyring_secret);
}

/// Another process re-pointed Groq to a proxy and entered the proxy's key;
/// this tab, stale, confirms the address row unchanged (the editor opens
/// filled). The file ends at this tab's address with no mark: the proxy's key
/// is never fetched for Groq's own server.
#[test]
fn confirming_the_address_unchanged_does_not_take_the_key_another_process_entered() {
    let mut setup = Setup::new(config(None));
    let mut other = config(None);
    other.claim_key_mark(&name("Groq"));
    other.provider_mut(&name("Groq")).base_url = Some("https://proxy.example/v1".to_string());
    other.apply_key_change(&name("Groq"), Some("sk-proxy".to_string().into()));
    agent::config::save_config_to_path(&setup.path, &other).expect("the other process saves");

    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.edit("base-url", "https://api.groq.com/openai/v1");
    let saved = setup.on_disk();
    assert_eq!(
        saved.provider_base_url(&name("Groq")).as_deref(),
        Some("https://api.groq.com/openai/v1")
    );
    assert!(!saved.providers[&name("Groq")].has_keyring_secret);
}
