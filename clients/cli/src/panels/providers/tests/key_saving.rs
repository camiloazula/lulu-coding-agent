//! Providers tab tests of a key written off the event loop: the saving row, and what undoes it.

use super::*;

/// The form hands the loop the write instead of making it: nothing is in the
/// keyring or the config yet, the key row says `saving…`, no other edit
/// lands, and the key is nowhere a `Debug` or a row could print it.
#[test]
fn a_key_is_handed_to_the_loop_and_the_row_says_saving() {
    const KEY: &str = "sk-saving-CANARY-0123456789";
    let mut setup = Setup::new(config(None));
    let action = setup.type_a_key(KEY);
    assert!(matches!(action, PanelAction::WriteKey(_)), "{action:?}");
    assert!(
        !format!("{action:?}").contains(KEY),
        "the key is not in Debug"
    );

    assert_eq!(
        setup.row("api-key").kind,
        RowKind::Value {
            value: None,
            unset: "saving…".to_string()
        }
    );
    assert!(setup
        .writer
        .credentials()
        .get("provider:Local Ollama")
        .unwrap()
        .is_none());
    assert!(!setup.cfg.providers[&name("Local Ollama")].has_keyring_secret);

    // Meanwhile no other edit lands.
    let before = setup.cfg.provider_base_url(&name("Local Ollama"));
    assert!(matches!(
        setup.edit("base-url", "http://elsewhere.example/v1"),
        PanelAction::None
    ));
    assert_eq!(setup.cfg.provider_base_url(&name("Local Ollama")), before);

    // The keyring answered: the row is a set key again.
    let next = setup.finish(action);
    assert!(matches!(next, PanelAction::ReloadConfig), "{next:?}");
    assert_eq!(
        setup.row("api-key").kind,
        RowKind::Value {
            value: None,
            unset: "••••••••  set".to_string()
        }
    );
    assert!(setup.global.providers[&name("Local Ollama")].has_keyring_secret);
}

/// While a key is written the hint row offers no `enter edit`: nothing changes
/// until the keyring answers, and the keymap says so instead of a notice after
/// the press. When the write ends the edit is back.
#[test]
fn while_a_key_saves_the_hint_row_offers_no_edit() {
    let offers_edit = |setup: &Setup| {
        setup
            .sheet
            .sheet()
            .keymap()
            .bindings()
            .iter()
            .any(|binding| binding.action == crate::keymap::Action::Edit)
    };
    let mut setup = Setup::new(config(None));
    let action = setup.type_a_key("sk-saving");
    setup.focus("base-url");
    assert!(!offers_edit(&setup), "no edit while the key saves");
    setup.finish(action);
    setup.focus("base-url");
    assert!(offers_edit(&setup), "the edit is back once it ends");
}

/// A refusal puts everything back: the key row is `not set` again, the config
/// has no mark, and the words are the ones the form always gave.
#[test]
fn a_refused_key_write_puts_everything_back() {
    let mut setup = Setup::with_store(config(None), DenyingStore(MemoryStore::new()));
    let action = setup.type_a_key("sk-refused");
    assert!(matches!(action, PanelAction::WriteKey(_)));

    let PanelAction::Message(text) = setup.finish(action) else {
        panic!("a message");
    };
    assert!(text.contains("denied access"), "{text}");
    assert!(text.ends_with("It was not saved anywhere."), "{text}");
    assert!(!text.contains("sk-refused"), "{text}");
    assert_eq!(
        setup.row("api-key").kind,
        RowKind::Value {
            value: None,
            unset: "not set".to_string()
        }
    );
    assert!(!setup.cfg.providers[&name("Local Ollama")].has_keyring_secret);
    assert!(!setup.global.providers[&name("Local Ollama")].has_keyring_secret);
    assert!(
        !setup.cfg.keyring_unavailable(),
        "a refusal is not an absence"
    );
    assert!(!setup.on_disk().providers[&name("Local Ollama")].has_keyring_secret);
}

/// A keyring found to be absent is remembered, as it was when the form wrote
/// on the loop.
#[test]
fn an_unavailable_keyring_is_remembered_by_the_write_that_found_it() {
    let mut setup = Setup::with_store(config(None), MemoryStore::unavailable());
    let action = setup.type_a_key("sk-nowhere");
    let PanelAction::Message(text) = setup.finish(action) else {
        panic!("a message");
    };
    assert!(text.contains("no OS keyring is available"), "{text}");
    assert!(setup.cfg.keyring_unavailable() && setup.global.keyring_unavailable());
}

/// A new provider with a typed key is not created until the keyring has the
/// key: the form stays, saying `saving…`, then the list takes over.
#[test]
fn a_new_provider_waits_for_its_key_and_then_the_list_takes_over() {
    let mut setup = empty_setup();
    setup.add();
    setup.edit("name", "Groq");
    setup.edit("base-url", "https://api.groq.com/openai/v1");
    setup.edit("api-key", "sk-x");
    setup.focus("create");
    let action = setup.press_raw(KeyCode::Enter, KeyModifiers::NONE);
    assert!(matches!(action, PanelAction::WriteKey(_)), "{action:?}");

    assert_eq!(
        setup.sheet.sheet().title(),
        "New provider",
        "still the form"
    );
    assert!(setup.cfg.providers.is_empty(), "nothing is created yet");
    assert_eq!(
        setup.row("api-key").kind,
        RowKind::Value {
            value: None,
            unset: "saving…".to_string()
        }
    );
    assert!(
        matches!(setup.press(KeyCode::Enter), PanelAction::None),
        "a second create is ignored"
    );

    let next = setup.finish(action);
    assert!(matches!(
        next,
        PanelAction::ReloadConfigWithMessage(ref text) if text == "Created provider Groq."
    ));
    assert_eq!(setup.sheet.sheet().title(), "Providers");
    assert_eq!(
        setup.sheet.sheet().focused().map(|row| row.id.as_str()),
        Some("provider:Groq")
    );
    assert!(setup.on_disk().providers[&name("Groq")].has_keyring_secret);
}

/// A refused creation leaves the form open with its draft, for another try.
#[test]
fn a_refused_creation_keeps_the_form_and_its_draft() {
    let mut setup = Setup::with_store(Config::default(), DenyingStore(MemoryStore::new()));
    setup.add();
    setup.edit("name", "Groq");
    setup.edit("base-url", "https://api.groq.com/openai/v1");
    setup.edit("api-key", "sk-x");
    setup.focus("create");
    let action = setup.press_raw(KeyCode::Enter, KeyModifiers::NONE);

    let PanelAction::Message(text) = setup.finish(action) else {
        panic!("a message");
    };
    assert!(text.ends_with("Nothing was created."), "{text}");
    assert_eq!(setup.sheet.sheet().title(), "New provider");
    assert!(setup.cfg.providers.is_empty());
    assert_eq!(
        setup.row("api-key").kind,
        RowKind::Value {
            value: None,
            unset: "••••••••  set".to_string()
        },
        "the typed key is still held, and the row no longer says saving"
    );
    assert_eq!(
        setup.row("name").kind,
        RowKind::Value {
            value: Some("Groq".to_string()),
            unset: "not set".to_string()
        }
    );
}

/// `esc` while the keyring waits leaves the form, and the write still ends
/// whole: the key and its mark, or (for a creation) the provider with them.
#[test]
fn leaving_the_form_while_a_key_is_written_does_not_undo_the_write() {
    // An existing provider.
    let mut setup = Setup::new(config(None));
    let action = setup.type_a_key("sk-left");
    setup.press(KeyCode::Esc);
    assert_eq!(setup.sheet.sheet().title(), "Providers", "left the form");
    setup.finish(action);
    assert!(setup.global.providers[&name("Local Ollama")].has_keyring_secret);
    assert!(setup.cfg.api_key(&name("Local Ollama")).is_some());
    assert!(setup
        .writer
        .credentials()
        .get("provider:Local Ollama")
        .unwrap()
        .is_some());

    // A new provider.
    let mut setup = empty_setup();
    setup.add();
    setup.edit("name", "Groq");
    setup.edit("base-url", "https://api.groq.com/openai/v1");
    setup.edit("api-key", "sk-x");
    setup.focus("create");
    let action = setup.press_raw(KeyCode::Enter, KeyModifiers::NONE);
    setup.press(KeyCode::Esc);
    assert_eq!(setup.sheet.sheet().title(), "Providers");
    setup.finish(action);
    assert!(setup.on_disk().providers[&name("Groq")].has_keyring_secret);
    assert!(setup
        .writer
        .credentials()
        .get("provider:Groq")
        .unwrap()
        .is_some());
    assert_eq!(setup.ids(), ["provider:Groq", "add"], "the list shows it");
}
