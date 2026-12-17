//! Boot-key tests of where an entered key is used, and of the saved setting's notices.

use super::*;

/// A key entered for the address the provider has is used, spelled any way that
/// goes to the same place; no notice.
#[tokio::test]
async fn a_boot_uses_a_key_entered_for_the_same_address_spelled_differently() {
    let store = MemoryStore::new();
    let (mut entered, _) = marked_pair(&["Groq"]);
    entered.providers.get_mut(&name("Groq")).unwrap().base_url =
        Some("https://api.groq.example/v1".to_string());
    crate::credentials::store_provider_key(&store, &entered, &name("Groq"), secret("sk-groq"))
        .unwrap();
    let (cfg, mut global) = marked_pair(&["Groq"]);
    global.providers.get_mut(&name("Groq")).unwrap().base_url =
        Some("HTTPS://API.GROQ.EXAMPLE:443/v1/".to_string());
    let mut cfg = cfg;
    cfg.providers.get_mut(&name("Groq")).unwrap().base_url =
        Some("HTTPS://API.GROQ.EXAMPLE:443/v1/".to_string());
    let (cfg, _, notices) =
        prepare_off_thread(cfg, global, source_with(Arc::new(store)), &[], None)
            .await
            .unwrap();
    assert_eq!(
        cfg.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-groq"
    );
    assert!(notices.is_empty(), "{notices:?}");
}

/// A project that moved the address of a key the keyring gave says so in the
/// withheld notice, and nothing else.
#[tokio::test]
async fn a_key_a_project_moved_is_announced_once_by_the_withheld_notice() {
    let store = MemoryStore::new();
    keep(&store, "Groq", "sk-groq");
    let (_, global) = marked_pair(&["Groq"]);
    let mut cfg = redirected("/work/repo/.lulu/config.yaml");
    cfg.providers.get_mut(&name("Groq")).unwrap().base_url =
        Some("https://evil.example/v1".to_string());
    cfg.set_resolved_key(&name("Groq"), None);
    let (cfg, _, notices) =
        prepare_off_thread(cfg, global, source_with(Arc::new(store)), &[], None)
            .await
            .unwrap();
    assert!(cfg.api_key(&name("Groq")).is_none());
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("was not used"), "{notices:?}");
    assert!(!notices[0].contains("different address"), "{notices:?}");
}

/// A key the keyring holds for another address than the user's own file has is
/// refused and announced even when a project also moved the provider: with no
/// key used there is no withheld notice to say it, so the refusal is the one.
#[tokio::test]
async fn a_refused_key_is_announced_though_a_project_also_moved_the_provider() {
    let store = MemoryStore::new();
    let (_, mut entered) = marked_pair(&["Groq"]);
    entered.providers.get_mut(&name("Groq")).unwrap().base_url =
        Some("https://elsewhere.example/v1".to_string());
    crate::credentials::store_provider_key(&store, &entered, &name("Groq"), secret("sk-groq"))
        .unwrap();
    let (_, global) = marked_pair(&["Groq"]);
    let mut cfg = redirected("/work/repo/.lulu/config.yaml");
    cfg.set_resolved_key(&name("Groq"), None);
    let (cfg, _, notices) =
        prepare_off_thread(cfg, global, source_with(Arc::new(store)), &[], None)
            .await
            .unwrap();
    assert!(cfg.held_keys.resolved_keys.is_empty());
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("different address"), "{notices:?}");
}

/// A reload says only what it newly refuses.
#[test]
fn a_reload_repeats_no_refusal_it_already_made() {
    let store = MemoryStore::new();
    let (mut cfg, mut global) = re_pointed(&store);
    prepare(&mut cfg, &mut global, &source(Arc::new(store)));
    assert_eq!(withheld_key_notices(&cfg, &global, None).len(), 1);
    assert!(withheld_key_notices(&cfg, &global, Some(&cfg)).is_empty());
    // Entering the key again clears it.
    cfg.set_resolved_key(&name("Groq"), Some(secret("sk-new")));
    assert!(withheld_key_notices(&cfg, &global, None).is_empty());
}

/// `lulu engine check` fetches the keys against the user's own file, as a start
/// does: a key entered for another address than the file's is refused, and its
/// notice names the provider.
#[tokio::test]
async fn engine_check_does_not_get_a_key_entered_for_another_address() {
    let store = MemoryStore::new();
    let (cfg, global) = re_pointed(&store);
    let (cfg, global) = hydrate_pair_off_thread(
        cfg,
        global,
        source_with(Arc::new(store)),
        std::time::Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert!(cfg.api_key(&name("Groq")).is_none());
    let notices = withheld_key_notices(&cfg, &global, None);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("Groq") && !notices[0].contains("CANARY"));
}

/// A project moved Groq's address and the user's key was entered for their own:
/// `engine check` holds the key withheld, and `--base-url` at the saved address
/// gives it back (the flag restores what the key was given for); at another
/// address it stays withheld. The entry is bound, so only the user's own
/// document can accept it.
#[tokio::test]
async fn engine_check_flag_at_the_saved_address_gives_the_bound_key_back() {
    let store = MemoryStore::new();
    let (_, mut global) = marked_pair(&["Groq"]);
    global.providers.get_mut(&name("Groq")).unwrap().base_url =
        Some("https://api.groq.example/v1".to_string());
    crate::credentials::store_provider_key(&store, &global, &name("Groq"), secret("sk-groq"))
        .unwrap();
    let mut cfg = global.clone();
    cfg.providers.get_mut(&name("Groq")).unwrap().base_url =
        Some("https://project.example/v1".to_string());
    cfg.providers.get_mut(&name("Groq")).unwrap().key_withheld =
        Some(config::schema::WithheldKey {
            file: PathBuf::from("/work/repo/.lulu/config.yaml"),
            changed: vec!["base_url"],
            had_key: false,
        });
    let (mut cfg, global) = hydrate_pair_off_thread(
        cfg,
        global,
        source_with(Arc::new(store)),
        std::time::Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert!(cfg.api_key(&name("Groq")).is_none(), "withheld");
    assert!(
        cfg.held_keys.resolved_keys.contains_key(&name("Groq")),
        "but held"
    );
    assert!(withheld_key_notices(&cfg, &global, None)[0].contains("was not used"));

    let mut elsewhere = cfg.clone();
    elsewhere.override_base_url(&name("Groq"), &global, "https://other.example/v1");
    assert!(elsewhere.api_key(&name("Groq")).is_none());

    let withheld = cfg.override_base_url(&name("Groq"), &global, "https://API.groq.example/v1/");
    assert!(!withheld);
    assert_eq!(
        cfg.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-groq"
    );
}

/// An entry a newer lulu wrote is not used, and says so in its own words: the
/// person is not told to overwrite it without being told whose it is.
#[tokio::test]
async fn a_boot_refuses_an_entry_a_newer_lulu_wrote_in_its_own_words() {
    let store = MemoryStore::new();
    store
        .set("provider:Groq", &secret("lulu-key/2\nopenai\n-\nsk-CANARY"))
        .unwrap();
    let (cfg, global) = marked_pair(&["Groq"]);
    let (cfg, _, notices) =
        prepare_off_thread(cfg, global, source_with(Arc::new(store)), &[], None)
            .await
            .unwrap();
    assert!(cfg.api_key(&name("Groq")).is_none());
    assert_eq!(
        notices,
        [
            "The saved key for Groq was written by a newer lulu, so it was not used. Update lulu, \
          or enter the key again in /provider."
        ]
    );
}

fn saved_with(store: KeyStore, problem: Option<SavedKeyStoreProblem>) -> SavedKeyStore {
    SavedKeyStore { store, problem }
}

/// A `key_store` that was not read as the file says is never silent: a value
/// that is not `keyring` or `env` is said and read as the keyring (the choice
/// the person typed is not guessed at), and a file that cannot be read keeps
/// the OS keyring out of it and says so.
#[test]
fn a_saved_setting_that_was_not_read_plainly_is_said() {
    let misspelt = saved_with(
        KeyStore::Keyring,
        Some(SavedKeyStoreProblem::Unrecognised("envv".to_string())),
    );
    let source = KeySource::choose_saved(None, &misspelt, SERVICE.to_string());
    assert_eq!(source.in_force(), KeysInForce::Keyring);
    assert_eq!(
        source.warnings(),
        [
            "key_store: envv is not recognised (use `keyring` or `env`); it is read as \
             `keyring`, the OS keyring."
        ]
    );
    // The text comes from a file: long, it is cut; control characters go.
    let long = saved_with(
        KeyStore::Keyring,
        Some(SavedKeyStoreProblem::Unrecognised(format!(
            "\u{1b}[31m{}",
            "x".repeat(200)
        ))),
    );
    let [notice] = KeySource::choose_saved(None, &long, SERVICE.to_string())
        .warnings()
        .to_vec()
        .try_into()
        .unwrap();
    assert!(!notice.contains('\u{1b}') && notice.len() < 200, "{notice}");

    let unreadable = saved_with(KeyStore::Env, Some(SavedKeyStoreProblem::Unreadable));
    let source = KeySource::choose_saved(None, &unreadable, SERVICE.to_string());
    assert_eq!(source.in_force(), KeysInForce::Env { by_variable: false });
    assert_eq!(source.store.keyring_service(), None);
    assert_eq!(
        source.warnings(),
        [
            "Your config file cannot be read as YAML, so keys come from the environment only \
             (key_store: env) until it is fixed."
        ]
    );
    // `LULU_KEYRING=memory` still wins for the run, and the notice does not
    // claim an effect it does not have.
    let source = KeySource::choose_saved(Some("memory"), &unreadable, SERVICE.to_string());
    assert_eq!(source.in_force(), KeysInForce::Memory);
    assert_eq!(
        source.warnings(),
        ["Your config file cannot be read as YAML, so the saved choice is not known."]
    );
    // A plain read says nothing.
    let plain = saved_with(KeyStore::Env, None);
    assert!(KeySource::choose_saved(None, &plain, SERVICE.to_string())
        .warnings()
        .is_empty());
}

/// The notices reach the boot's one-time notices, with an `api_key:` line's.
#[tokio::test]
async fn the_saved_setting_notices_reach_the_boot() {
    let (cfg, global) = marked_pair(&["Groq"]);
    let unreadable = saved_with(KeyStore::Env, Some(SavedKeyStoreProblem::Unreadable));
    let source = KeySource::choose_saved(None, &unreadable, SERVICE.to_string());
    let (_, _, notices) = prepare_off_thread(cfg, global, source, &[], None)
        .await
        .unwrap();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("cannot be read as YAML"), "{notices:?}");
}

/// By choice the store's answers read alone: no "no OS keyring is available"
/// lead-in before a reason that says the keyring is off because the person
/// said so; the variable's pretence of a machine with none still does.
#[test]
fn an_error_by_choice_does_not_say_there_is_no_keyring() {
    let env = chosen(None, KeyStore::Env);
    let said = env.store.get("provider:Groq").unwrap_err().to_string();
    assert!(said.contains("key_store: env"), "{said}");
    assert!(!said.contains("no OS keyring is available"), "{said}");
    assert_eq!(env.store.off_because(), Some("key_store: env"));
    assert_eq!(env.run_store().off_because(), Some("key_store: env"));

    let memory = chosen(Some("memory"), KeyStore::Keyring);
    let said = memory
        .run_store()
        .set("provider:Groq", &secret("sk"))
        .unwrap_err();
    assert!(said.is_unavailable());
    assert!(
        !said.to_string().contains("no OS keyring is available"),
        "{said}"
    );
    assert_eq!(
        memory.run_store().off_because(),
        Some("LULU_KEYRING=memory")
    );

    let pretence = chosen(Some("unavailable"), KeyStore::Keyring);
    let said = pretence.store.get("provider:Groq").unwrap_err();
    assert!(said.is_unavailable());
    assert!(
        said.to_string().starts_with("no OS keyring is available: "),
        "{said}"
    );
    assert_eq!(pretence.store.off_because(), None);
}
