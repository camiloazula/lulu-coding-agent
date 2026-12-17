//! Providers tab tests of a project-moved address, and deletes and renames that fail or time out.

use super::*;

/// The merged view holds the key a project withheld: nothing is sent, and the
/// form warns that the key is not used here.
#[test]
fn a_key_a_project_withheld_is_held_and_the_form_warns() {
    let mut setup = moved_by_project();
    assert!(
        setup.cfg.api_key(&name("Groq")).is_none(),
        "nothing is sent"
    );
    assert!(setup
        .cfg
        .held_keys
        .resolved_keys
        .contains_key(&name("Groq")));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let row = setup.row("api-key");
    assert!(row.failed, "the key row is a warning");
    assert!(
        row.detail.contains("Not used in this project"),
        "{}",
        row.detail
    );
}

/// A deletion whose file cannot be written puts the key back in the keyring,
/// though a project moved the provider's address.
#[test]
fn a_failed_delete_keeps_the_key_though_a_project_moved_the_address() {
    let mut setup = moved_by_project();
    std::fs::write(&setup.path, "providers: [not: valid").unwrap();
    setup.focus("provider:Groq");
    setup.press_with(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("It was not deleted."), "{text}");
    assert_eq!(setup.stored_key("Groq").as_deref(), Some("sk-groq"));
    assert_eq!(
        setup.recorded("Groq").0.as_deref(),
        Some("https://api.groq.com/openai/v1"),
        "bound to the user's own address"
    );
}

/// The advice of the withheld notice, setting the address in the user's own
/// config, frees the key fetched at start in this session.
#[test]
fn setting_the_address_frees_a_key_fetched_at_start() {
    let mut setup = moved_by_project();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.edit("base-url", "https://api.groq.com/openai/v1");
    assert!(setup.cfg.key_withheld(&name("Groq")).is_none());
    assert_eq!(
        agent::credentials::ExposeSecret::expose_secret(&setup.cfg.api_key(&name("Groq")).unwrap()),
        "sk-groq"
    );
}

/// An engine pick that fills the empty base URL of a provider with a saved key
/// is a re-pointing too: the key's entry moves to the engine's usual address,
/// and the key is used there.
#[test]
fn an_engine_pick_that_fills_the_address_moves_the_saved_key() {
    let mut cfg = config(None);
    cfg.providers.get_mut(&name("Groq")).unwrap().base_url = None;
    let mut setup = Setup::new(cfg);
    assert_eq!(setup.recorded("Groq").0, None, "entered for the cloud");
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.focus("engine");
    setup.press(KeyCode::Enter);
    setup.focus("engine:ollama");
    let PanelAction::WriteKey(job) = setup.press_raw(KeyCode::Enter, KeyModifiers::NONE) else {
        panic!("a key write");
    };
    assert_eq!(
        setup.cfg.provider_base_url(&name("Groq")),
        None,
        "nothing changes until the keyring has moved the key"
    );
    let store = Arc::clone(setup.writer.credentials());
    job.run_to_end(
        store.as_ref(),
        &mut setup.cfg,
        &mut setup.global,
        &setup.writer,
    );
    assert_eq!(
        setup.recorded("Groq").0.as_deref(),
        Some("http://localhost:11434/v1")
    );
    assert_eq!(
        setup.hydrated("Groq"),
        (Some("sk-groq".to_string()), vec![])
    );
}

/// A re-pointing whose save does not finish in time may still land: the entry
/// is not moved back, and the person is told it may or may not have been made.
#[test]
fn a_re_pointing_whose_save_times_out_takes_nothing_back() {
    let mut setup = Setup::new(config(None));
    let store = Arc::clone(setup.writer.credentials());
    setup.writer = ConfigWriter::stalled();
    setup.writer.set_credentials(Arc::clone(&store));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit("base-url", "https://proxy.example/v1") else {
        panic!("a message");
    };
    assert!(text.contains("did not finish"), "{text}");
    assert!(text.contains("may or may not have been made"), "{text}");
    assert_eq!(
        setup.recorded("Groq").0.as_deref(),
        Some("https://proxy.example/v1"),
        "the entry is where the save may put the file"
    );
    assert_eq!(
        setup.cfg.provider_base_url(&name("Groq")).as_deref(),
        Some("https://api.groq.com/openai/v1"),
        "the documents did not move"
    );
}

/// A key the keyring refused shows `not set` with the reason on the row: the
/// start's notice scrolls away, the row stays.
#[test]
fn the_key_row_says_why_a_saved_key_is_not_used() {
    use agent::credentials::KeyRefusal;
    for (refusal, words) in [
        (KeyRefusal::OtherAddress, "entered for another address"),
        (KeyRefusal::Unreadable, "could not be read"),
        (KeyRefusal::NewerLulu, "written by a newer lulu"),
    ] {
        let mut cfg = config(None);
        cfg.set_resolved_key(&name("Groq"), None);
        cfg.held_keys.refused_keys.insert(name("Groq"), refusal);
        let mut setup = Setup::new(cfg);
        setup.focus("provider:Groq");
        setup.press(KeyCode::Enter);
        let row = setup.row("api-key");
        assert!(row.failed && row.detail.contains(words), "{}", row.detail);
    }
    // A key that is in use needs no such word.
    let mut cfg = config(None);
    cfg.held_keys
        .refused_keys
        .insert(name("Groq"), KeyRefusal::OtherAddress);
    let mut setup = Setup::new(cfg);
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    assert!(!setup.row("api-key").detail.contains("another address"));
}

/// The restore reads the user's own document: the key entered for the address
/// the entry records is the one it holds, whether or not the merged view holds a
/// withheld one.
#[test]
fn a_failed_delete_restores_the_user_documents_key_with_its_binding() {
    let mut setup = moved_by_project();
    let mut merged = (*setup.cfg).clone();
    merged.set_resolved_key(&name("Groq"), None);
    setup.cfg = Arc::new(merged);
    std::fs::write(&setup.path, "providers: [not: valid").unwrap();
    setup.focus("provider:Groq");
    setup.press_with(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("It was not deleted."), "{text}");
    assert_eq!(
        setup.recorded("Groq"),
        (
            Some("https://api.groq.com/openai/v1".to_string()),
            "openai".to_string(),
            "sk-groq".to_string()
        )
    );
}

/// A key the session does not hold (the keyring refused it as bound to another
/// address) is still in the keyring after a deletion that cannot be saved: the
/// entry is put back exactly as it was.
#[test]
fn a_failed_delete_puts_back_an_entry_the_session_does_not_hold() {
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
    for config in [&mut setup.cfg, &mut setup.global] {
        Arc::make_mut(config).set_resolved_key(&name("Groq"), None);
    }
    std::fs::write(&setup.path, "providers: [not: valid").unwrap();
    setup.focus("provider:Groq");
    setup.press_with(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("It was not deleted."), "{text}");
    assert_eq!(
        setup.recorded("Groq"),
        (
            Some("https://other.example/v1".to_string()),
            "openai".to_string(),
            "sk-elsewhere".to_string()
        ),
        "as it was"
    );
}

/// Another process entered a newer key since this one started: a deletion that
/// cannot be saved puts that entry back, not the session's older key.
#[test]
fn a_failed_delete_does_not_overwrite_a_newer_key_with_the_sessions() {
    let mut setup = Setup::new(config(None));
    agent::credentials::store_provider_key(
        setup.writer.credentials().as_ref(),
        &config(None),
        &name("Groq"),
        "sk-newer".to_string().into(),
    )
    .unwrap();
    std::fs::write(&setup.path, "providers: [not: valid").unwrap();
    setup.focus("provider:Groq");
    setup.press_with(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("It was not deleted."), "{text}");
    assert_eq!(setup.stored_key("Groq").as_deref(), Some("sk-newer"));
}

/// What the copy of a rename was made for must still be true when the config is
/// written: with the old provider gone, or the new name taken, between the two,
/// nothing is saved as renamed (the file would have neither name), the copy is
/// taken out again, and the words say so.
#[test]
fn a_rename_whose_providers_changed_meanwhile_is_refused_and_the_copy_taken_out() {
    type Change = fn(&mut Arc<Config>);
    let gone: Change = |doc| {
        Arc::make_mut(doc).remove_provider(&name("Groq"));
    };
    let taken: Change = |doc| {
        Arc::make_mut(doc).add_provider(
            name("Fast Groq"),
            agent::config::schema::ProviderConfig::default(),
        );
    };
    for change in [gone, taken] {
        let mut setup = Setup::new(config(None));
        let store = Arc::clone(setup.writer.credentials());
        let job = KeyJob::rename(name("Groq"), name("Fast Groq"), None);
        let copied = job.write().run(store.as_ref());
        assert!(store.get("provider:Fast Groq").unwrap().is_some());
        // Another change lands between the copy and the commit.
        change(&mut setup.cfg);
        change(&mut setup.global);

        let finished = job.finish(copied, &mut setup.cfg, &mut setup.global, &setup.writer);
        let Next::Step(undo) = finished.next else {
            panic!("the copy is taken out again: {:?}", finished.next);
        };
        let taken_out = undo.write().run(store.as_ref());
        let done = undo.finish(taken_out, &mut setup.cfg, &mut setup.global, &setup.writer);
        assert!(
            matches!(&done.next, Next::Refused(words) if words.contains("changed meanwhile")
                && words.ends_with("It was not renamed.")),
            "{:?}",
            done.next
        );
        assert!(store.get("provider:Fast Groq").unwrap().is_none());
        assert_eq!(setup.stored_key("Groq").as_deref(), Some("sk-groq"));
        assert!(setup.on_disk().providers.contains_key(&name("Groq")));
        assert!(!setup.on_disk().providers.contains_key(&name("Fast Groq")));
    }
}

/// A save that does not finish in time may still land: the deletion says the
/// outcome is unknown and does not put the key back (a deletion that landed
/// would leave it behind for a provider that is gone).
#[test]
fn a_deletion_whose_save_times_out_does_not_put_the_key_back() {
    let mut setup = Setup::new(config(None));
    let store = Arc::clone(setup.writer.credentials());
    setup.writer = ConfigWriter::stalled();
    setup.writer.set_credentials(Arc::clone(&store));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.focus("delete");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("did not finish"), "{text}");
    assert!(text.contains("may or may not have been deleted"), "{text}");
    assert!(!text.contains("It was not deleted"), "{text}");
    assert!(
        store.get("provider:Groq").unwrap().is_none(),
        "not put back"
    );
    assert!(
        setup.cfg.providers.contains_key(&name("Groq")),
        "the documents are as they were"
    );
}

/// A deletion whose save times out, with the keyring unreachable for the
/// removal, does not claim the key is gone: it may remain there.
#[test]
fn a_timed_out_deletion_with_no_keyring_says_the_key_may_remain() {
    let mut setup = Setup::with_store(config(None), MemoryStore::unavailable());
    let store = Arc::clone(setup.writer.credentials());
    setup.writer = ConfigWriter::stalled();
    setup.writer.set_credentials(store);
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.focus("delete");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("did not finish"), "{text}");
    assert!(text.contains("its key may remain there"), "{text}");
    assert!(!text.contains("is gone"), "{text}");
}
