//! A stale writer keeps what another process saved; the lock and the fail-safes.

use super::*;

/// Load A, load B; A saves a key (and its mark); B then saves an unrelated
/// setting from its older document. The mark stays: it is the only thing that
/// makes boot fetch the key. B's own setting lands too.
#[test]
fn a_stale_writer_keeps_the_mark_another_process_saved() {
    let home = seeded();
    let mut saver = home.load();
    let mut stale = home.load();

    saver.apply_key_change(&named("Groq"), Some(key()));
    persist(&home, &mut saver);
    assert!(home.load().providers[&named("Groq")].has_keyring_secret);

    stale.profile = Some("claude".to_string());
    persist(&home, &mut stale);

    let saved = home.load();
    assert!(
        saved.providers[&named("Groq")].has_keyring_secret,
        "the stale save dropped the mark"
    );
    assert_eq!(saved.profile.as_deref(), Some("claude"), "B's own change");
}

/// `key_store` is saved like any top-level setting, and the default leaves the
/// file again: choosing `keyring` after `env` removes the line.
#[test]
fn the_key_store_is_saved_and_the_default_leaves_the_file() {
    use crate::schema::KeyStore;

    let home = seeded();
    let mut cfg = home.load();
    cfg.set_key_store(KeyStore::Env);
    persist(&home, &mut cfg);
    let text = std::fs::read_to_string(home.file()).unwrap();
    assert!(text.contains("key_store: env"), "{text}");
    assert_eq!(home.load().key_store(), KeyStore::Env);

    let mut cfg = home.load();
    cfg.set_key_store(KeyStore::Keyring);
    persist(&home, &mut cfg);
    let text = std::fs::read_to_string(home.file()).unwrap();
    assert!(!text.contains("key_store"), "{text}");
}

/// Where keys are kept is the file's unless this process chose it: A saves
/// `env`; B, loaded before, saves an unrelated setting (every mode, effort or
/// profile switch saves) and must not turn the choice back into the keyring.
#[test]
fn a_stale_writer_keeps_the_key_store_another_process_saved() {
    use crate::schema::KeyStore;

    let home = seeded();
    let mut saver = home.load();
    let mut stale = home.load();

    saver.set_key_store(KeyStore::Env);
    persist(&home, &mut saver);
    assert_eq!(home.load().key_store(), KeyStore::Env);

    stale.profile = Some("claude".to_string());
    persist(&home, &mut stale);
    let saved = home.load();
    assert_eq!(saved.key_store(), KeyStore::Env, "the stale save undid env");
    assert_eq!(saved.profile.as_deref(), Some("claude"), "B's own change");
    // The document takes what was written, so its next save claims nothing.
    assert_eq!(stale.key_store(), KeyStore::Env);
    stale.profile = Some("local".to_string());
    persist(&home, &mut stale);
    assert_eq!(home.load().key_store(), KeyStore::Env);

    // A choice made here wins over the file's, once: B chooses the keyring.
    stale.set_key_store(KeyStore::Keyring);
    persist(&home, &mut stale);
    assert_eq!(home.load().key_store(), KeyStore::Keyring);
    // And the other way: a stale document that never chose keeps the file's
    // absence of the setting.
    let mut other = home.load();
    saver.profile = Some("remote".to_string());
    persist(&home, &mut saver);
    assert_eq!(home.load().key_store(), KeyStore::Keyring);
    other.profile = Some("x".to_string());
    persist(&home, &mut other);
    assert_eq!(home.load().key_store(), KeyStore::Keyring);
}

/// The mark is the file's unless this process set it: a key another process
/// removed is not marked again by a stale document, and this process's own
/// removal of a key wins over a mark the file has.
#[test]
fn a_mark_is_the_files_unless_this_process_changed_it() {
    let home = seeded();
    let mut saver = home.load();
    saver.apply_key_change(&named("Groq"), Some(key()));
    persist(&home, &mut saver);

    // B starts with the mark; A then removes the key; B's save keeps it removed.
    let mut stale = home.load();
    saver.apply_key_change(&named("Groq"), None);
    persist(&home, &mut saver);
    stale.profile = Some("claude".to_string());
    persist(&home, &mut stale);
    assert!(!home.load().providers[&named("Groq")].has_keyring_secret);

    // C sets a key, D (stale, unmarked) removes its own: the removal is D's.
    let mut setter = home.load();
    let mut remover = home.load();
    setter.apply_key_change(&named("Groq"), Some(key()));
    persist(&home, &mut setter);
    remover.apply_key_change(&named("Groq"), None);
    persist(&home, &mut remover);
    assert!(!home.load().providers[&named("Groq")].has_keyring_secret);

    // And D setting a key wins over a file with none.
    let mut again = home.load();
    again.apply_key_change(&named("Groq"), Some(key()));
    persist(&home, &mut again);
    assert!(home.load().providers[&named("Groq")].has_keyring_secret);
}

/// A provider another process added is not dropped by a stale save, with its
/// own mark; one this process deleted or renamed away stays gone.
#[test]
fn a_stale_writer_keeps_a_provider_another_process_added() {
    let home = seeded();
    let mut saver = home.load();
    let mut stale = home.load();

    saver.providers.insert(named("Fast"), section());
    saver.apply_key_change(&named("Fast"), Some(key()));
    persist(&home, &mut saver);

    stale.profile = Some("claude".to_string());
    persist(&home, &mut stale);

    let saved = home.load();
    assert!(
        saved.providers[&named("Fast")].has_keyring_secret,
        "the stale save dropped a provider another process added"
    );
    assert!(saved.providers.contains_key(&named("Groq")));
}

#[test]
fn a_provider_this_process_removed_or_renamed_stays_out_of_the_file() {
    let home = seeded();
    let mut cfg = home.load();
    cfg.providers.insert(named("Fast"), section());
    cfg.providers.insert(named("Slow"), section());
    persist(&home, &mut cfg);

    let mut mine = home.load();
    assert!(mine.remove_provider(&named("Fast")).is_some());
    assert!(mine.rename_provider(&named("Slow"), &named("Steady")));
    persist(&home, &mut mine);

    let saved = home.load();
    let names: Vec<_> = saved.providers.keys().map(ProviderName::as_str).collect();
    assert_eq!(names, ["Groq", "Steady"]);

    // Removing a name that is not there records nothing.
    assert!(mine.remove_provider(&named("Nothing")).is_none());
    assert!(!mine
        .save_base
        .changed_this_session
        .removed_providers
        .contains(&named("Nothing")));
}

/// The fail-safes still decide first: a document that lost its providers is
/// refused, and with the explicit leave, the providers it deleted go.
#[test]
fn the_fail_safes_still_refuse_a_lost_state_write() {
    let home = seeded();
    let lost = Config {
        model: Some("Groq:m".parse().unwrap()),
        ..Config::default()
    };
    let err = save_config_to_path(&home.file(), &lost).expect_err("no providers");
    assert!(matches!(err, ConfigError::ProviderWipe { .. }), "{err:?}");

    let mut deleted = home.load();
    deleted.remove_provider(&named("Groq"));
    deleted.model = None;
    let leave = Removal {
        every_provider: true,
        model: true,
    };
    save_config_to_path_removing(&home.file(), &deleted, leave).unwrap();
    let saved = home.load();
    assert!(saved.providers.is_empty() && saved.model.is_none());
}

/// A save waits for another process's save of the same file: with the lock
/// held it does not write, and it does once the lock is released.
#[test]
fn a_save_waits_for_the_lock_another_save_holds() {
    let home = seeded();
    let cfg = home.load();
    let held = secure_storage::open_private_lock(&lock_path(&home.file())).unwrap();
    held.lock().unwrap();

    let path = home.file();
    let mut changed = cfg;
    changed.profile = Some("claude".to_string());
    // A wait far longer than the test: the save can only end by getting the lock.
    let save = std::thread::spawn(move || {
        save_waiting_for_the_lock(&path, &changed, Removal::NONE, Duration::from_mins(1))
    });
    std::thread::sleep(Duration::from_millis(200));
    assert!(!save.is_finished(), "the save did not wait for the lock");
    assert!(home.load().profile.is_none());

    drop(held);
    save.join().unwrap().unwrap();
    assert_eq!(home.load().profile.as_deref(), Some("claude"));
}

/// A holder that never lets go does not stall a save for good: after the wait
/// it goes ahead, as saves did before there was a lock.
#[test]
fn a_save_goes_ahead_when_the_lock_is_never_released() {
    let home = seeded();
    let held = secure_storage::open_private_lock(&lock_path(&home.file())).unwrap();
    held.lock().unwrap();
    let mut cfg = home.load();
    cfg.profile = Some("claude".to_string());
    save_waiting_for_the_lock(&home.file(), &cfg, Removal::NONE, Duration::from_millis(50))
        .expect("saved without the lock");
    assert_eq!(home.load().profile.as_deref(), Some("claude"));
    drop(held);
}

/// The lock file is the owner's alone, like the config file.
#[cfg(unix)]
#[test]
fn the_lock_file_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let home = seeded();
    let mode = std::fs::metadata(lock_path(&home.file()))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

/// Another process created `Y` with a key for its address; this process, stale,
/// creates its own keyless `Y` for another address. The file ends with this
/// process's address and NO mark: the other's key must never be fetched for an
/// address it was not given for.
#[test]
fn a_keyless_create_over_a_provider_another_process_created_with_a_key() {
    let home = seeded();
    let mut other = home.load();
    let mut stale = home.load();

    other.add_provider(named("Y"), section_at(3));
    other.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut other);

    stale.add_provider(named("Y"), section_at(2));
    persist(&home, &mut stale);

    let saved = home.load();
    let y = &saved.providers[&named("Y")];
    assert_eq!(y.base_url.as_deref(), Some("http://localhost:2/v1"));
    assert!(
        !y.has_keyring_secret,
        "the other process's key would go to :2"
    );
}

/// The same with a rename: this process renames its keyless `Groq` onto `Y`.
#[test]
fn a_keyless_rename_onto_a_provider_another_process_created_with_a_key() {
    let home = seeded();
    let mut other = home.load();
    let mut stale = home.load();

    other.add_provider(named("Y"), section_at(3));
    other.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut other);

    assert!(stale.rename_provider(&named("Groq"), &named("Y")));
    persist(&home, &mut stale);

    let saved = home.load();
    let y = &saved.providers[&named("Y")];
    assert_eq!(y.base_url.as_deref(), Some("http://localhost:1/v1"));
    assert!(!y.has_keyring_secret);
}

/// An edit that creates a section (a form field on a name with no section yet)
/// does not take the file's mark for another section of that name: here the
/// address rule alone decides (the addresses differ); that the creation claims
/// the mark is pinned by `a_section_created_through_an_edit_has_its_own_mark_at_the_files_address`.
#[test]
fn an_edit_that_creates_a_section_does_not_take_the_files_mark() {
    let home = seeded();
    let mut other = home.load();
    let mut stale = home.load();

    other.add_provider(named("Y"), section_at(3));
    other.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut other);

    let section = stale.provider_mut(&named("Y"));
    section.protocol = Some(model::BackendProtocol::OpenAi);
    section.base_url = Some("http://localhost:2/v1".to_string());
    persist(&home, &mut stale);

    assert!(!home.load().providers[&named("Y")].has_keyring_secret);
    // Editing a section that is there already leaves the mark the file's.
    let mut edit = home.load();
    let mut stale = home.load();
    edit.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut edit);
    stale.provider_mut(&named("Y")).constrain_tools = Some(true);
    persist(&home, &mut stale);
    assert!(home.load().providers[&named("Y")].has_keyring_secret);
}

/// A section the file has that names no protocol (added by hand) is carried
/// into the output, so the protocol check refuses the save, as a loud error
/// instead of the section silently vanishing from the file.
#[test]
fn a_hand_added_section_with_no_protocol_makes_the_save_refuse() {
    let home = seeded();
    let cfg = home.load();
    let text = "providers:\n  Groq:\n    protocol: openai-compatible\n  Hand:\n    base_url: http://localhost:9/v1\n";
    std::fs::write(home.file(), text).unwrap();
    let err = save_config_to_path(&home.file(), &cfg).expect_err("no protocol for Hand");
    assert!(
        matches!(err, ConfigError::UnresolvedProtocol { .. }),
        "{err:?}"
    );
    assert_eq!(std::fs::read_to_string(home.file()).unwrap(), text);
}

/// Another process moved `Y` to `:3` and entered a key for it; this process, stale
/// (it still has `Y` at `:2`), saves an unrelated setting. The file goes back
/// to `:2`, and the key for `:3` is not marked: it would be fetched and sent
/// to `:2`.
#[test]
fn a_stale_writer_never_gives_a_moved_provider_the_other_processs_key() {
    let home = seeded_with_y();
    let mut stale = home.load();
    move_y_with_a_key(&home, 3);

    stale.profile = Some("claude".to_string());
    persist(&home, &mut stale);

    let y = &home.load().providers[&named("Y")];
    assert_eq!(y.base_url.as_deref(), Some("http://localhost:2/v1"));
    assert!(!y.has_keyring_secret, "a key for :3 would be sent to :2");
}

/// The same on the official cloud: both processes have a keyless `openai` with
/// no address; one moves it to a local server and enters a key; the stale one
/// writes it back with no address, which is the vendor's cloud.
#[test]
fn a_stale_writer_never_sends_a_local_key_to_the_official_cloud() {
    let home = Home::new();
    let openai = ProviderName::openai();
    let mut seed = Config::default();
    seed.add_provider(openai.clone(), ProviderConfig::default());
    persist(&home, &mut seed);
    let mut stale = home.load();
    let mut other = home.load();

    other.claim_key_mark(&openai);
    other.provider_mut(&openai).base_url = Some("http://localhost:3/v1".to_string());
    other.apply_key_change(&openai, Some(key()));
    persist(&home, &mut other);

    stale.profile = Some("claude".to_string());
    persist(&home, &mut stale);

    let saved = home.load();
    assert_eq!(saved.provider_base_url(&openai), None);
    assert!(!saved.providers[&openai].has_keyring_secret);
}

/// One process, a deliberate edit: the address of a provider with a key moves,
/// the file still has the old one when the save is made, and the mark stays
/// with its key, because this process chose the address.
#[test]
fn editing_the_address_of_a_provider_with_a_key_keeps_the_mark() {
    let home = seeded_with_y();
    let mut mine = home.load();
    mine.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut mine);

    let mut edited = home.load();
    assert!(edited.providers[&named("Y")].has_keyring_secret);
    edited.claim_key_mark(&named("Y"));
    edited.provider_mut(&named("Y")).base_url = Some("http://localhost:4/v1".to_string());
    persist(&home, &mut edited);

    let y = &home.load().providers[&named("Y")];
    assert_eq!(y.base_url.as_deref(), Some("http://localhost:4/v1"));
    assert!(y.has_keyring_secret);
}

/// This process set a key for `Y` at `:2` (its mark is its own); another
/// process moves `Y` to `:3` and enters its key; this process saves before it
/// has reloaded. The file goes back to `:2` and carries no mark: the keyring now
/// holds the other process's key, which `:2` must not get.
#[test]
fn a_claimed_mark_is_dropped_when_another_process_moved_the_provider() {
    let home = seeded_with_y();
    let mut mine = home.load();
    mine.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut mine);

    move_y_with_a_key(&home, 3);
    mine.profile = Some("claude".to_string());
    persist(&home, &mut mine);

    let y = &home.load().providers[&named("Y")];
    assert_eq!(y.base_url.as_deref(), Some("http://localhost:2/v1"));
    assert!(!y.has_keyring_secret);
}

/// The same, with this process re-pointing `Y` to `:4` meanwhile.
#[test]
fn a_stale_re_pointing_does_not_take_the_key_another_process_entered() {
    let home = seeded_with_y();
    let mut mine = home.load();
    mine.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut mine);

    move_y_with_a_key(&home, 3);
    mine.claim_key_mark(&named("Y"));
    mine.provider_mut(&named("Y")).base_url = Some("http://localhost:4/v1".to_string());
    persist(&home, &mut mine);

    let y = &home.load().providers[&named("Y")];
    assert_eq!(y.base_url.as_deref(), Some("http://localhost:4/v1"));
    assert!(!y.has_keyring_secret);
}
