//! Providers tab tests of a key bound to its address: re-pointing a provider moves its key.

use super::*;

/// The form's key write records the address the provider has: the key typed for
/// Local Ollama is bound to its `base_url` and protocol.
#[test]
fn a_key_typed_in_the_form_is_stored_with_its_address() {
    let mut setup = Setup::new(config(None));
    let PanelAction::WriteKey(job) = setup.type_a_key("sk-ollama") else {
        panic!("a key write");
    };
    let store = Arc::clone(setup.writer.credentials());
    job.run_to_end(
        store.as_ref(),
        &mut setup.cfg,
        &mut setup.global,
        &setup.writer,
    );
    assert_eq!(
        setup.recorded("Local Ollama"),
        (
            Some("http://localhost:11434/v1".to_string()),
            "openai".to_string(),
            "sk-ollama".to_string()
        )
    );
    assert_eq!(
        setup.hydrated("Local Ollama").0.as_deref(),
        Some("sk-ollama")
    );
}

/// Changing the base URL of a provider with a saved key moves the key with it:
/// the entry is rewritten for the new address and the key is used there.
#[test]
fn re_pointing_a_provider_moves_its_saved_key_to_the_new_address() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let action = setup.edit_raw("base-url", "https://proxy.example/v1");
    let PanelAction::WriteKey(job) = action else {
        panic!("a key write, not a bare edit: {action:?}");
    };
    assert_eq!(
        setup.cfg.provider_base_url(&name("Groq")).as_deref(),
        Some("https://api.groq.com/openai/v1"),
        "nothing changes until the keyring has moved the key"
    );
    let store = Arc::clone(setup.writer.credentials());
    let (settled, next) = job.run_to_end(
        store.as_ref(),
        &mut setup.cfg,
        &mut setup.global,
        &setup.writer,
    );
    assert!(settled.saved && !settled.created);
    assert!(matches!(next.into_action(), PanelAction::ReloadConfig));
    assert_eq!(
        setup.recorded("Groq").0.as_deref(),
        Some("https://proxy.example/v1")
    );
    assert_eq!(
        setup.on_disk().provider_base_url(&name("Groq")).as_deref(),
        Some("https://proxy.example/v1")
    );
    assert_eq!(
        setup.hydrated("Groq"),
        (Some("sk-groq".to_string()), vec![])
    );
    assert!(setup.cfg.api_key(&name("Groq")).is_some());
}

/// The protocol is half of the address: switching it moves the key's protocol.
#[test]
fn re_pointing_the_protocol_moves_the_saved_key_too() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.pick("protocol", "protocol:anthropic-compatible");
    assert_eq!(setup.recorded("Groq").1, "anthropic");
    assert_eq!(
        setup.hydrated("Groq"),
        (Some("sk-groq".to_string()), vec![])
    );
}

/// A provider with no saved key is re-pointed at once, as any setting: no key
/// write, nothing to move.
#[test]
fn re_pointing_a_provider_without_a_saved_key_is_a_plain_edit() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Local Ollama");
    setup.press(KeyCode::Enter);
    assert!(matches!(
        setup.edit_raw("base-url", "http://localhost:9999/v1"),
        PanelAction::ReloadConfig
    ));
    assert_eq!(
        setup
            .cfg
            .provider_base_url(&name("Local Ollama"))
            .as_deref(),
        Some("http://localhost:9999/v1")
    );
}

/// A spelling of the same address is no re-pointing: the key stays as it is.
#[test]
fn restating_the_address_moves_nothing() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    assert!(matches!(
        setup.edit_raw("base-url", "https://API.groq.com/openai/v1/"),
        PanelAction::ReloadConfig
    ));
    assert_eq!(
        setup.recorded("Groq").0.as_deref(),
        Some("https://api.groq.com/openai/v1"),
        "the entry was not touched"
    );
}

/// A keyring that refuses the move changes nothing, and says why: the provider
/// keeps its address and its key keeps working there.
#[test]
fn a_keyring_that_refuses_the_move_leaves_the_provider_as_it_was() {
    let mut setup = Setup::new(config(None));
    let inner = Arc::clone(setup.writer.credentials());
    setup.writer.set_credentials(Arc::new(NoWrites(inner)));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit("base-url", "https://proxy.example/v1") else {
        panic!("a message");
    };
    assert!(
        text.contains("Could not move the saved key of Groq")
            && text.contains("Nothing was changed"),
        "{text}"
    );
    assert_eq!(
        setup.cfg.provider_base_url(&name("Groq")).as_deref(),
        Some("https://api.groq.com/openai/v1")
    );
    assert_eq!(
        setup.on_disk().provider_base_url(&name("Groq")).as_deref(),
        Some("https://api.groq.com/openai/v1")
    );
    assert_eq!(
        setup.hydrated("Groq"),
        (Some("sk-groq".to_string()), vec![])
    );
}

/// A file that cannot be written after the key moved puts the old address back
/// in the entry: the file and the entry still agree.
#[test]
fn a_re_pointing_whose_save_fails_puts_the_old_address_back() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    std::fs::write(&setup.path, "providers: [not: valid").unwrap();
    let PanelAction::Message(text) = setup.edit("base-url", "https://proxy.example/v1") else {
        panic!("a message");
    };
    assert!(text.contains("It was not made"), "{text}");
    assert_eq!(
        setup.recorded("Groq").0.as_deref(),
        Some("https://api.groq.com/openai/v1"),
        "the entry is back at the address the file has"
    );
    assert_eq!(
        setup.cfg.provider_base_url(&name("Groq")).as_deref(),
        Some("https://api.groq.com/openai/v1")
    );
}

/// An entry entered for another address is not this change's to move: it stays
/// as it is, and a start still refuses it.
#[test]
fn a_re_pointing_does_not_launder_a_key_entered_for_another_address() {
    let mut setup = Setup::new(config(None));
    let mut elsewhere = config(None);
    elsewhere.providers.get_mut(&name("Groq")).unwrap().base_url =
        Some("https://other.example/v1".to_string());
    agent::credentials::store_provider_key(
        setup.writer.credentials().as_ref(),
        &elsewhere,
        &name("Groq"),
        "sk-elsewhere".to_string().into(),
    )
    .unwrap();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.edit("base-url", "https://proxy.example/v1");
    assert_eq!(
        setup.recorded("Groq").0.as_deref(),
        Some("https://other.example/v1")
    );
    let (held, refused) = setup.hydrated("Groq");
    assert_eq!(held, None);
    assert_eq!(
        refused,
        [(name("Groq"), agent::credentials::KeyRefusal::OtherAddress)]
    );
}

/// With the keyring known to be unreachable the edit is made and the message
/// says the saved key stays recorded for the old address.
#[test]
fn re_pointing_with_an_unreachable_keyring_says_the_key_stays_behind() {
    let mut cfg = config(None);
    cfg.set_keyring_unavailable(true);
    let mut setup = Setup::new(cfg);
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::ReloadConfigWithMessage(text) =
        setup.edit_raw("base-url", "https://proxy.example/v1")
    else {
        panic!("a message with the reload");
    };
    assert!(text.contains("enter it again"), "{text}");
    assert_eq!(
        setup.cfg.provider_base_url(&name("Groq")).as_deref(),
        Some("https://proxy.example/v1")
    );
}

/// Renaming copies the entry as it is, address and all.
#[test]
fn a_rename_copies_the_address_with_the_key() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.edit("name", "Fast Groq");
    assert_eq!(
        setup.recorded("Fast Groq"),
        (
            Some("https://api.groq.com/openai/v1".to_string()),
            "openai".to_string(),
            "sk-groq".to_string()
        )
    );
    assert_eq!(setup.hydrated("Fast Groq").0.as_deref(), Some("sk-groq"));
}

/// The move never makes a key match an address it was not entered for: an entry
/// bound elsewhere is still refused under the new name.
#[test]
fn a_rename_does_not_launder_a_key_entered_for_another_address() {
    let mut setup = Setup::new(config(None));
    let mut elsewhere = config(None);
    elsewhere.providers.get_mut(&name("Groq")).unwrap().base_url =
        Some("https://other.example/v1".to_string());
    agent::credentials::store_provider_key(
        setup.writer.credentials().as_ref(),
        &elsewhere,
        &name("Groq"),
        "sk-elsewhere".to_string().into(),
    )
    .unwrap();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.edit("name", "Fast Groq");
    let (held, refused) = setup.hydrated("Fast Groq");
    assert_eq!(held, None);
    assert_eq!(
        refused,
        [(
            name("Fast Groq"),
            agent::credentials::KeyRefusal::OtherAddress
        )]
    );
}

/// A key this process holds that the keyring does not give (a locked keyring at
/// boot) is bound to the provider's address when a rename has to copy it.
#[test]
fn a_rename_binds_the_sessions_copy_to_the_providers_address() {
    let mut setup = Setup::new(config(None));
    setup.writer.credentials().delete("provider:Groq").unwrap();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.edit("name", "Fast Groq");
    assert_eq!(
        setup.recorded("Fast Groq"),
        (
            Some("https://api.groq.com/openai/v1".to_string()),
            "openai".to_string(),
            "sk-groq".to_string()
        )
    );
}
