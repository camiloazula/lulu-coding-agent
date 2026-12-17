//! Providers tab tests of the form: creating a provider, what it refuses, and its delete.

use super::*;

/// From an empty list: Add provider, the four fields, Create provider. The
/// file has the provider with its protocol, base URL and the mark and NO key;
/// the keyring holds the key; the list shows the new row focused.
#[test]
fn creating_a_provider_writes_the_section_and_the_key_to_the_keyring() {
    const KEY: &str = "sk-new-CANARY-0123456789";
    let mut setup = empty_setup();
    assert_eq!(setup.ids(), ["add"]);
    let action = setup.create("Groq", "https://api.groq.com/openai/v1", Some(KEY));
    assert!(matches!(
        action,
        PanelAction::ReloadConfigWithMessage(ref text) if text == "Created provider Groq."
    ));
    assert_eq!(
        setup.global.save_base.changed_this_session,
        agent::config::schema::SessionChanges::default(),
        "a save ends the claims it acted on"
    );
    assert_eq!(setup.sheet.sheet().title(), "Providers", "back on the list");
    assert_eq!(setup.ids(), ["provider:Groq", "add"]);
    assert_eq!(
        setup.sheet.sheet().focused().map(|row| row.id.as_str()),
        Some("provider:Groq")
    );
    assert_eq!(
        setup.row("provider:Groq").kind,
        RowKind::Link {
            value: "API key set".to_string()
        }
    );

    setup.writer.flush().unwrap();
    let text = std::fs::read_to_string(&setup.path).unwrap();
    assert!(!text.contains(KEY) && !text.contains("api_key"), "{text}");
    assert!(text.contains("has_keyring_secret: true"), "{text}");
    let saved = setup.on_disk();
    let groq = &saved.providers[&name("Groq")];
    assert_eq!(groq.protocol, Some(agent::BackendProtocol::OpenAi));
    assert_eq!(
        groq.base_url.as_deref(),
        Some("https://api.groq.com/openai/v1")
    );
    assert!(groq.has_keyring_secret);
    assert_eq!(setup.stored_key("Groq").as_deref(), Some(KEY));
    // Bound to the address the new section has.
    let bound =
        agent::credentials::read_provider_key(setup.writer.credentials().as_ref(), &name("Groq"))
            .unwrap()
            .unwrap()
            .unwrap();
    assert_eq!(
        bound.address().base_url.as_deref(),
        Some("https://api.groq.com/openai/v1")
    );
    assert_eq!(bound.address().protocol, "openai");
}

/// Five providers of one protocol, back to back, none overwriting another; a
/// name taken is refused with a message.
#[test]
fn five_providers_coexist_and_a_duplicate_name_is_refused() {
    let mut setup = empty_setup();
    for (provider, url) in [
        ("Local Ollama", "http://localhost:11434/v1"),
        ("oMLX", "http://localhost:8000/v1"),
        ("Groq", "https://api.groq.com/openai/v1"),
        ("Work OpenAI", "https://api.openai.com/v1"),
        ("OpenRouter", "https://openrouter.ai/api/v1"),
    ] {
        let key = (provider != "Local Ollama").then_some("sk-x");
        assert!(matches!(
            setup.create(provider, url, key),
            PanelAction::ReloadConfigWithMessage(_)
        ));
    }
    let saved = setup.on_disk();
    assert_eq!(saved.providers.len(), 5);
    for (provider, url) in [
        ("Groq", "https://api.groq.com/openai/v1"),
        ("oMLX", "http://localhost:8000/v1"),
    ] {
        assert_eq!(
            saved.provider_base_url(&name(provider)).as_deref(),
            Some(url)
        );
    }
    assert!(!saved.providers[&name("Local Ollama")].has_keyring_secret);

    setup.add();
    let PanelAction::Message(text) = setup.edit("name", "Groq") else {
        panic!("a message");
    };
    assert!(text.contains("already exists"), "{text}");
}

/// A name must be a valid provider name; creating needs one, and a base URL
/// for a custom name unless the engine supplies its usual address.
#[test]
fn creating_validates_the_name_and_the_base_url() {
    let mut setup = empty_setup();
    setup.add();
    setup.focus("create");
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("Name the provider"), "{text}");

    let PanelAction::Message(text) = setup.edit("name", "bad:name") else {
        panic!("a message");
    };
    assert!(text.starts_with("Provider name:"), "{text}");

    setup.edit("name", "Groq");
    setup.focus("create");
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("A base URL is needed"), "{text}");
    assert!(setup.cfg.providers.is_empty(), "nothing was created");

    // An engine with a usual address supplies it.
    setup.pick("engine", "engine:ollama");
    assert_eq!(
        setup.row("base-url").kind,
        RowKind::Value {
            value: Some("http://localhost:11434/v1".to_string()),
            unset: "not set".to_string()
        }
    );
    setup.focus("create");
    assert!(matches!(
        setup.press(KeyCode::Enter),
        PanelAction::ReloadConfigWithMessage(_)
    ));
    let saved = setup.on_disk();
    assert_eq!(
        saved.provider_engine(&name("Groq")),
        agent::model::EngineChoice::Named(agent::model::Engine::Ollama)
    );

    // The two names with an official cloud need no base URL.
    setup.add();
    setup.edit("name", "openai");
    setup.focus("create");
    assert!(matches!(
        setup.press(KeyCode::Enter),
        PanelAction::ReloadConfigWithMessage(_)
    ));
}

/// `esc` discards a new provider; a key typed before creation is held in
/// memory only and never shows in Debug.
#[test]
fn escaping_a_new_provider_discards_it_and_its_key() {
    const KEY: &str = "sk-draft-CANARY-0123456789";
    let mut setup = empty_setup();
    setup.add();
    setup.edit("name", "Brand New");
    setup.edit("api-key", KEY);
    assert_eq!(
        setup.row("api-key").kind,
        RowKind::Value {
            value: None,
            unset: "••••••••  set".to_string()
        }
    );
    assert!(
        !format!("{:?}", setup.sheet).contains(KEY),
        "the key never reaches Debug"
    );
    setup.press(KeyCode::Esc);
    assert_eq!(setup.sheet.sheet().title(), "Providers");
    assert!(setup.cfg.providers.is_empty());
    assert!(setup
        .writer
        .credentials()
        .get("provider:Brand New")
        .unwrap()
        .is_none());
    assert!(!setup.on_disk().providers.contains_key(&name("Brand New")));
}

/// With no keyring a key cannot be typed into a new provider either.
#[test]
fn a_new_provider_refuses_a_key_without_a_keyring() {
    let mut setup = empty_setup();
    Arc::make_mut(&mut setup.cfg).set_keyring_unavailable(true);
    setup.add();
    setup.edit("name", "Groq");
    let PanelAction::Message(text) = setup.edit("api-key", "sk-x") else {
        panic!("a message");
    };
    assert!(text.contains("No OS keyring"), "{text}");
    assert_eq!(
        setup.row("api-key").kind,
        RowKind::Value {
            value: None,
            unset: "keyring unavailable".to_string()
        }
    );
}

/// A keyring that refuses leaves the new provider uncreated.
#[test]
fn a_keyring_that_refuses_creates_nothing() {
    let mut setup = empty_setup();
    setup
        .writer
        .set_credentials(Arc::new(MemoryStore::unavailable()));
    setup.add();
    setup.edit("name", "Groq");
    setup.edit("base-url", "https://api.groq.com/openai/v1");
    // The refusal shows when the key is saved into the draft's creation.
    Arc::make_mut(&mut setup.cfg).set_keyring_unavailable(false);
    setup.edit("api-key", "sk-x");
    setup.focus("create");
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("Nothing was created"), "{text}");
    assert!(setup.cfg.providers.is_empty());
    assert!(!setup.on_disk().providers.contains_key(&name("Groq")));
}

/// A creation whose save does not finish in time may still land: the key
/// stays in the keyring, and the person is told the provider may or may not
/// have been created.
#[test]
fn a_creation_whose_save_times_out_keeps_its_key() {
    let mut setup = empty_setup();
    let store = Arc::clone(setup.writer.credentials());
    setup.writer = ConfigWriter::stalled();
    setup.writer.set_credentials(Arc::clone(&store));
    let PanelAction::Message(text) =
        setup.create("Groq", "https://api.groq.com/openai/v1", Some("sk-x"))
    else {
        panic!("a message");
    };
    assert_eq!(
        setup.stored_key("Groq").as_deref(),
        Some("sk-x"),
        "the key is there for the provider the save may still write"
    );
    assert!(text.contains("did not finish"), "{text}");
    assert!(text.contains("may or may not have been created"), "{text}");
    assert!(setup.cfg.providers.is_empty(), "the documents did not move");
}

/// A creation with no key whose save does not finish in time says the same:
/// the provider may or may not have been created.
#[test]
fn a_creation_with_no_key_whose_save_times_out_says_it_may_have_been_made() {
    let mut setup = empty_setup();
    setup.writer = ConfigWriter::stalled();
    let PanelAction::Message(text) = setup.create("Groq", "https://api.groq.com/openai/v1", None)
    else {
        panic!("a message");
    };
    assert!(text.contains("did not finish"), "{text}");
    assert!(text.contains("may or may not have been created"), "{text}");
    assert!(setup.cfg.providers.is_empty(), "the documents did not move");
}

/// The Anthropic protocol has no strict tool calls and its own engine list;
/// switching an existing provider's protocol resets an engine that does not
/// serve the new one, and the form follows.
#[test]
fn the_protocol_decides_the_rows_and_resets_an_engine_that_does_not_serve_it() {
    let mut setup = empty_setup();
    setup.add();
    assert!(setup.ids().contains(&"strict-tools".to_string()));
    setup.pick("protocol", "protocol:anthropic-compatible");
    assert!(
        !setup.ids().contains(&"strict-tools".to_string()),
        "{:?}",
        setup.ids()
    );
    assert_eq!(
        setup.row("protocol").kind,
        RowKind::Link {
            value: "anthropic-compatible".to_string()
        }
    );
    // The engines offered are the protocol's.
    setup.focus("engine");
    setup.press(KeyCode::Enter);
    let offered: Vec<String> = setup.ids();
    assert!(
        offered.contains(&"engine:anthropic".to_string()),
        "{offered:?}"
    );
    assert!(
        !offered.contains(&"engine:openai".to_string()),
        "{offered:?}"
    );
    setup.press(KeyCode::Esc);
    setup.press(KeyCode::Esc);

    // An existing OpenAI-protocol provider on a named engine: switching to
    // Anthropic resets an engine that does not serve it.
    let mut cfg = config(None);
    cfg.providers.get_mut(&name("Groq")).unwrap().engine = Some(agent::model::EngineChoice::Named(
        agent::model::Engine::MlxLm,
    ));
    let mut setup = Setup::new(cfg);
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.pick("protocol", "protocol:anthropic-compatible");
    assert_eq!(
        setup.on_disk().protocol_of(&name("Groq")),
        Some(agent::BackendProtocol::Anthropic)
    );
    assert_eq!(
        setup.on_disk().provider_engine(&name("Groq")),
        agent::model::EngineChoice::Auto,
        "mlx_lm does not speak the Anthropic protocol"
    );
    assert!(!setup.ids().contains(&"strict-tools".to_string()));
}

/// A plain `http` base URL to a host outside the local network is refused with
/// the transport check's words; a local one passes.
#[test]
fn a_cleartext_base_url_outside_the_local_network_is_refused() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit("base-url", "http://api.example.com/v1") else {
        panic!("a message");
    };
    assert!(
        text.contains("cleartext") || text.contains("http"),
        "{text}"
    );
    assert_eq!(
        setup.cfg.provider_base_url(&name("Groq")).as_deref(),
        Some("https://api.groq.com/openai/v1"),
        "unchanged"
    );
    assert!(matches!(
        setup.edit("base-url", "http://192.168.1.20:8000/v1"),
        PanelAction::ReloadConfig
    ));
}

/// Delete from the form: it asks, then removes the entry and its keyring item
/// and goes back to the list.
#[test]
fn the_forms_delete_asks_then_removes_the_provider_and_its_key() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.focus("delete");
    setup.press(KeyCode::Enter);
    assert!(
        setup.cfg.providers.contains_key(&name("Groq")),
        "it asked first"
    );
    let PanelAction::ReloadConfigWithMessage(text) = setup.press(KeyCode::Enter) else {
        panic!("a reload");
    };
    assert_eq!(text, "Deleted provider Groq.");
    assert_eq!(setup.sheet.sheet().title(), "Providers");
    assert!(!setup.on_disk().providers.contains_key(&name("Groq")));
    assert!(setup
        .writer
        .credentials()
        .get("provider:Groq")
        .unwrap()
        .is_none());
}
