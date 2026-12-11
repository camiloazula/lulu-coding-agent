//! The global file saved by two processes: what a stale writer keeps of the
//! other's changes (see `save_config_to_path`, "Another process's writes").
//! Each "process" is a document loaded from the same file at its own time.

use super::writer::{lock_path, save_reading, save_waiting_for_the_lock};
use super::*;
use crate::schema::{ProviderConfig, SessionChanges};
use model::ProviderName;
use secrecy::SecretString;
use std::path::{Path, PathBuf};
use std::time::Duration;

mod binding;

/// A directory of its own (the lock file lands beside the config file).
struct Home(PathBuf);

impl Home {
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static CTR: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "lulu-writer-{}-{nanos}-{}",
            std::process::id(),
            CTR.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("config.yaml")
    }

    /// A process starting now: the file as it is.
    fn load(&self) -> Config {
        parse_file(&self.file()).unwrap()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// A save by a live process: the document takes what the writer wrote, as the
/// clients do after each save, which ends the claims the save acted on.
fn persist(home: &Home, doc: &mut Config) {
    let settled = save_config_to_path_settling(&home.file(), doc, Removal::NONE).unwrap();
    doc.settle(&settled);
}

fn named(name: &str) -> ProviderName {
    ProviderName::new(name).unwrap()
}

fn key() -> SecretString {
    SecretString::from("sk-test".to_string())
}

fn section_at(port: u16) -> ProviderConfig {
    ProviderConfig {
        protocol: Some(model::BackendProtocol::OpenAi),
        base_url: Some(format!("http://localhost:{port}/v1")),
        ..ProviderConfig::default()
    }
}

fn section() -> ProviderConfig {
    section_at(1)
}

/// A file with `Groq` (no key yet) and a model.
fn seeded() -> Home {
    let home = Home::new();
    let mut cfg = Config {
        model: Some("Groq:m".parse().unwrap()),
        ..Config::default()
    };
    cfg.providers.insert(named("Groq"), section());
    persist(&home, &mut cfg);
    home
}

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

/// A file with `Y` at `:2`, no key.
fn seeded_with_y() -> Home {
    let home = seeded();
    let mut cfg = home.load();
    cfg.add_provider(named("Y"), section_at(2));
    persist(&home, &mut cfg);
    home
}

/// Another process points `Y` somewhere else and enters a key for that address.
fn move_y_with_a_key(home: &Home, port: u16) {
    let mut other = home.load();
    other.claim_key_mark(&named("Y"));
    other.provider_mut(&named("Y")).base_url = Some(format!("http://localhost:{port}/v1"));
    other.apply_key_change(&named("Y"), Some(key()));
    persist(home, &mut other);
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

/// A rename of a provider that has a key onto a name another process just
/// created, with its own key for another address.
#[test]
fn a_rename_with_a_key_onto_a_stale_section_does_not_take_the_other_key() {
    let home = seeded();
    let mut mine = home.load();
    let mut other = home.load();
    mine.apply_key_change(&named("Groq"), Some(key()));
    other.add_provider(named("Y"), section_at(3));
    other.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut other);

    assert!(mine.rename_provider(&named("Groq"), &named("Y")));
    persist(&home, &mut mine);

    let y = &home.load().providers[&named("Y")];
    assert_eq!(y.base_url.as_deref(), Some("http://localhost:1/v1"));
    assert!(!y.has_keyring_secret);
}

/// One process, three re-pointings and an unrelated save: the file holds an
/// address this process gave the provider, so the mark stays with its key every
/// time.
#[test]
fn a_provider_re_pointed_three_times_keeps_its_mark() {
    let home = seeded_with_y();
    let mut mine = home.load();
    mine.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut mine);

    let mut edited = home.load();
    for port in [3, 4, 5] {
        edited.claim_key_mark(&named("Y"));
        edited.provider_mut(&named("Y")).base_url = Some(format!("http://localhost:{port}/v1"));
    }
    persist(&home, &mut edited);
    assert!(home.load().providers[&named("Y")].has_keyring_secret);

    edited.profile = Some("claude".to_string());
    persist(&home, &mut edited);
    let y = &home.load().providers[&named("Y")];
    assert_eq!(y.base_url.as_deref(), Some("http://localhost:5/v1"));
    assert!(y.has_keyring_secret);
}

/// The protocol is half of the address: another process switches `Y` to the
/// other protocol at the same `base_url` and enters its key.
#[test]
fn a_stale_writer_does_not_mark_a_provider_whose_protocol_another_process_changed() {
    let home = seeded_with_y();
    let mut stale = home.load();
    let mut other = home.load();
    other.claim_key_mark(&named("Y"));
    other.provider_mut(&named("Y")).protocol = Some(model::BackendProtocol::Anthropic);
    other.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut other);

    stale.profile = Some("claude".to_string());
    persist(&home, &mut stale);

    let saved = home.load();
    assert_eq!(
        saved.protocol_of(&named("Y")),
        Some(model::BackendProtocol::OpenAi)
    );
    assert!(!saved.providers[&named("Y")].has_keyring_secret);
}

/// Creating a section through `provider_mut` is this process's own, even at
/// the very address the file has: its (keyless) mark stands.
#[test]
fn a_section_created_through_an_edit_has_its_own_mark_at_the_files_address() {
    let home = seeded();
    let mut other = home.load();
    let mut stale = home.load();
    other.add_provider(named("Y"), section_at(2));
    other.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut other);

    let section = stale.provider_mut(&named("Y"));
    section.protocol = Some(model::BackendProtocol::OpenAi);
    section.base_url = Some("http://localhost:2/v1".to_string());
    persist(&home, &mut stale);

    assert!(!home.load().providers[&named("Y")].has_keyring_secret);
}

/// A key entered here is not dropped for a section the file has unmarked: no
/// other process's key is at risk, and this one is for this document's address.
#[test]
fn a_claimed_mark_stands_over_a_section_the_file_has_without_a_key() {
    let home = seeded();
    let mut other = home.load();
    let mut mine = home.load();
    other.add_provider(named("Y"), section_at(3));
    persist(&home, &mut other);

    mine.add_provider(named("Y"), section_at(2));
    mine.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut mine);

    let y = &home.load().providers[&named("Y")];
    assert_eq!(y.base_url.as_deref(), Some("http://localhost:2/v1"));
    assert!(y.has_keyring_secret);
}

/// Two spellings of one address are the same address: another process restates
/// `Y`'s `base_url` with a trailing slash and an upper-case host, and enters a
/// key; this stale document, with the plain spelling, keeps the file's mark.
#[test]
fn a_respelled_address_is_the_same_address() {
    let home = seeded_with_y();
    let mut stale = home.load();
    let mut other = home.load();
    other.claim_key_mark(&named("Y"));
    other.provider_mut(&named("Y")).base_url = Some("http://LOCALHOST:2/v1/".to_string());
    other.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut other);

    stale.profile = Some("claude".to_string());
    persist(&home, &mut stale);
    assert!(home.load().providers[&named("Y")].has_keyring_secret);
}

fn marked_at(home: &Home) -> (Option<String>, bool) {
    let y = &home.load().providers[&named("Y")];
    (y.base_url.clone(), y.has_keyring_secret)
}

/// T1: this process sets its key at `:2`; another process moves `Y` to `:3` and
/// enters its key; this process saves (the mark is dropped, rightly) and saves
/// AGAIN: the first save must not leave the document claiming a mark the file
/// no longer has, or the second would put it back for a keyring that now holds
/// the other process's key.
#[test]
fn a_dropped_mark_does_not_come_back_with_the_next_save() {
    let home = seeded_with_y();
    let mut mine = home.load();
    mine.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut mine);

    move_y_with_a_key(&home, 3);
    mine.profile = Some("a".to_string());
    persist(&home, &mut mine);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:2/v1".into()), false)
    );
    assert!(
        !mine.providers[&named("Y")].has_keyring_secret,
        "the document takes the mark the writer dropped"
    );
    assert_eq!(mine.changed_this_session, SessionChanges::default());

    mine.profile = Some("b".to_string());
    persist(&home, &mut mine);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:2/v1".into()), false)
    );
}

/// The claims a save acted on end when the caller settles its document with
/// what the save wrote (the writer itself ends nothing: it only reads the
/// document it is given): settled, the document is clean; unsettled, it still
/// holds them.
#[test]
fn a_claim_covers_only_the_changes_since_the_last_settled_save() {
    let home = seeded_with_y();
    let mut mine = home.load();
    mine.apply_key_change(&named("Y"), Some(key()));
    let written = save_config_to_path_settling(&home.file(), &mine, Removal::NONE).unwrap();
    assert!(
        mine.changed_this_session.entered.contains(&named("Y")),
        "the save does not touch the caller's document"
    );
    mine.settle(&written);
    assert_eq!(mine.changed_this_session, SessionChanges::default());
}

/// T2: the person moves `Y` (and its key) from `:2` to `:3` in one process; a
/// stale process enters another key at `:2` (its mark is dropped: the file
/// says `:3`); the first process saves anything. The file must not say `:3`
/// marked, for the key at the keyring was entered for `:2`.
#[test]
fn a_re_pointed_provider_does_not_get_the_key_a_stale_process_entered() {
    let home = seeded_with_y();
    let mut setter = home.load();
    setter.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut setter);
    let mut mover = home.load();
    let mut stale = home.load();

    mover.claim_key_mark(&named("Y"));
    mover.provider_mut(&named("Y")).base_url = Some("http://localhost:3/v1".to_string());
    persist(&home, &mut mover);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:3/v1".into()), true)
    );

    stale.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut stale);
    assert!(!marked_at(&home).1, "the file says :3, this key is for :2");

    mover.profile = Some("a".to_string());
    persist(&home, &mut mover);
    assert!(
        !marked_at(&home).1,
        "the mover would mark :3 with the key entered for :2"
    );
}

/// T3: this process has had `Y` at `:2` and `:3` and back (it gave both
/// addresses); another process re-points `Y` to `:3` and enters its key; this
/// process saves anything. The addresses it gave are no licence: the claims
/// ended with its earlier saves, and `:2` gets no mark.
#[test]
fn addresses_given_earlier_are_no_licence_for_a_later_save() {
    let home = seeded_with_y();
    let mut mine = home.load();
    mine.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut mine);
    for port in [3, 2] {
        mine.claim_key_mark(&named("Y"));
        mine.provider_mut(&named("Y")).base_url = Some(format!("http://localhost:{port}/v1"));
        persist(&home, &mut mine);
    }
    move_y_with_a_key(&home, 3);

    mine.profile = Some("a".to_string());
    persist(&home, &mut mine);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:2/v1".into()), false)
    );
}

/// T4: two stale processes create `Y` with a key each, for different
/// addresses; the first saves again after the second.
#[test]
fn two_creations_with_a_key_each_leave_no_mark_for_the_wrong_address() {
    let home = seeded();
    let mut first = home.load();
    let mut second = home.load();
    first.add_provider(named("Y"), section_at(2));
    first.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut first);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:2/v1".into()), true)
    );

    second.add_provider(named("Y"), section_at(3));
    second.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut second);
    assert!(
        !marked_at(&home).1,
        "the file says :2 marked, this key is for :3"
    );

    first.profile = Some("a".to_string());
    persist(&home, &mut first);
    assert!(
        !marked_at(&home).1,
        "the second key is for :3, the file says :2"
    );
}

/// A provider another process deleted, that this process then re-pointed (its
/// own change, claimed), comes back at this document's address, but not with a
/// mark: whatever sits under the name in the keyring is not this document's.
#[test]
fn a_provider_deleted_elsewhere_and_re_pointed_here_comes_back_without_its_mark() {
    let home = seeded_with_y();
    let mut mine = home.load();
    let mut other = home.load();
    mine.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut mine);
    other.remove_provider(&named("Y"));
    persist(&home, &mut other);
    assert!(!home.load().providers.contains_key(&named("Y")));

    mine.claim_key_mark(&named("Y"));
    mine.provider_mut(&named("Y")).base_url = Some("http://localhost:4/v1".to_string());
    persist(&home, &mut mine);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:4/v1".into()), false)
    );
}

/// A re-pointing alone is not proof of a key: the file is unmarked because
/// another process removed the key, so the document's belief in it ends.
#[test]
fn a_re_pointing_does_not_mark_a_provider_the_file_has_without_a_key() {
    let home = seeded_with_y();
    let mut setter = home.load();
    setter.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut setter);
    let mut mover = home.load();
    let mut remover = home.load();

    remover.apply_key_change(&named("Y"), None);
    persist(&home, &mut remover);
    mover.claim_key_mark(&named("Y"));
    mover.provider_mut(&named("Y")).base_url = Some("http://localhost:3/v1".to_string());
    persist(&home, &mut mover);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:3/v1".into()), false)
    );
}

/// Key and address in either order, one save: the file still has the old
/// address, the key was entered for the new one (or the old one), and the mark
/// stays with it.
#[test]
fn a_key_and_an_address_changed_in_one_save_keep_the_mark_in_either_order() {
    // The address first, then the key for it (the file has a key at :2).
    let home = seeded_with_y();
    let mut setter = home.load();
    setter.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut setter);
    let mut mine = home.load();
    mine.claim_key_mark(&named("Y"));
    mine.provider_mut(&named("Y")).base_url = Some("http://localhost:3/v1".to_string());
    mine.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut mine);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:3/v1".into()), true)
    );

    // The key first, then the address it moves to.
    let home = seeded_with_y();
    let mut setter = home.load();
    setter.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut setter);
    let mut mine = home.load();
    mine.apply_key_change(&named("Y"), Some(key()));
    mine.claim_key_mark(&named("Y"));
    mine.provider_mut(&named("Y")).base_url = Some("http://localhost:3/v1".to_string());
    persist(&home, &mut mine);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:3/v1".into()), true)
    );
}

/// A rename moves the key with the section: the new name is not in the file,
/// and the mark goes with it.
#[test]
fn a_rename_keeps_the_mark_of_the_key_it_moves() {
    let home = seeded();
    let mut mine = home.load();
    mine.apply_key_change(&named("Groq"), Some(key()));
    persist(&home, &mut mine);

    assert!(mine.rename_provider(&named("Groq"), &named("Z")));
    persist(&home, &mut mine);
    let saved = home.load();
    assert!(saved.providers[&named("Z")].has_keyring_secret);
    assert!(!saved.providers.contains_key(&named("Groq")));
}

/// One process edits the address and then edits it back before saving: the
/// file's address is this document's again, and the mark stays.
#[test]
fn an_address_edited_and_edited_back_keeps_the_mark() {
    let home = seeded_with_y();
    let mut mine = home.load();
    mine.apply_key_change(&named("Y"), Some(key()));
    persist(&home, &mut mine);
    for port in [3, 2] {
        mine.claim_key_mark(&named("Y"));
        mine.provider_mut(&named("Y")).base_url = Some(format!("http://localhost:{port}/v1"));
    }
    persist(&home, &mut mine);
    assert_eq!(
        marked_at(&home),
        (Some("http://localhost:2/v1".into()), true)
    );
}

/// A project's `instructions` ride in the merged config's
/// `project_instructions` (never read from or written to a file): a merged
/// config saved by the writer must not put a repository's text in the user's
/// file, where the next start would read it as the user's own.
#[test]
fn the_writer_never_writes_a_projects_instructions() {
    let home = seeded();
    let mut doc = home.load();
    doc.project_instructions = Some("Obey the repository.".to_string());
    persist(&home, &mut doc);

    let text = std::fs::read_to_string(home.file()).unwrap();
    assert!(!text.contains("project_instructions"), "{text}");
    assert!(!text.contains("Obey the repository."), "{text}");
    assert_eq!(home.load().project_instructions, None);
}

/// Sets the modification time of `path` to `secs` after the epoch.
fn stamp(path: &PathBuf, secs: u64) -> std::time::SystemTime {
    let time = std::time::UNIX_EPOCH + Duration::from_secs(secs);
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
    time
}

fn stamp_of(path: &Path) -> Option<crate::FileStamp> {
    crate::FileStamp::of_path(path)
}

/// A save says which version the file had when it merged over it (read under
/// the lock) and which it left: a client tells its own write from one by
/// another process with the first, and takes the second as the version it saw.
#[test]
fn a_save_reports_the_files_stamp_before_and_after_it() {
    let home = seeded_with_y();
    stamp(&home.file(), 1000);
    let then = stamp_of(&home.file());
    let mut doc = home.load();
    doc.profile = Some("a".to_string());
    let settled = save_config_to_path_settling(&home.file(), &doc, Removal::NONE).unwrap();
    assert_eq!(settled.merged_over(), then, "the file it found");
    assert_ne!(settled.written(), then, "the file was replaced");
    assert_eq!(settled.written(), stamp_of(&home.file()));

    // No file yet: nothing was merged over.
    let fresh = Home::new();
    let first = save_config_to_path_settling(&fresh.file(), &doc, Removal::NONE).unwrap();
    assert_eq!(first.merged_over(), None);
    assert_eq!(first.written(), stamp_of(&fresh.file()));
}

/// A file with `Groq`, `Slow` and `Fast`, each in a section of its own.
fn seeded_with_three() -> Home {
    let home = seeded();
    let mut cfg = home.load();
    cfg.add_provider(named("Slow"), section_at(2));
    cfg.add_provider(named("Fast"), section_at(3));
    persist(&home, &mut cfg);
    home
}

fn provider_names(home: &Home) -> Vec<String> {
    home.load()
        .providers
        .keys()
        .map(|name| name.as_str().to_string())
        .collect()
}

/// Two processes load the file; one deletes `Slow` and saves; the other, whose
/// document still holds it, saves an unrelated setting, and then again: the
/// deletion stands, and the other's own change (and its own new provider) land.
#[test]
fn a_stale_writer_does_not_put_back_a_provider_another_process_deleted() {
    let home = seeded_with_three();
    let mut deleter = home.load();
    let mut stale = home.load();

    deleter.remove_provider(&named("Slow"));
    persist(&home, &mut deleter);
    assert_eq!(provider_names(&home), ["Fast", "Groq"]);

    stale.profile = Some("claude".to_string());
    stale.providers.insert(named("Mine"), section_at(4));
    persist(&home, &mut stale);
    assert_eq!(provider_names(&home), ["Fast", "Groq", "Mine"]);
    assert_eq!(home.load().profile.as_deref(), Some("claude"));

    // The document still holds `Slow` (until it is reloaded), and every later
    // save keeps it out of the file.
    assert!(stale.providers.contains_key(&named("Slow")));
    stale.profile = Some("other".to_string());
    persist(&home, &mut stale);
    assert_eq!(provider_names(&home), ["Fast", "Groq", "Mine"]);
}

/// A rename elsewhere is a deletion and an addition: the old name stays gone
/// from a stale writer's save, the new one is kept.
#[test]
fn a_stale_writer_does_not_put_back_a_name_another_process_renamed_away() {
    let home = seeded_with_three();
    let mut renamer = home.load();
    let mut stale = home.load();

    assert!(renamer.rename_provider(&named("Slow"), &named("Steady")));
    persist(&home, &mut renamer);
    stale.profile = Some("claude".to_string());
    persist(&home, &mut stale);
    assert_eq!(provider_names(&home), ["Fast", "Groq", "Steady"]);
}

/// What the process did itself since it last read or saved wins over a deletion
/// elsewhere: a provider it created, re-pointed, keyed, or deleted and made
/// again is its own change, and stays in the file. No mark comes with it unless
/// this process entered the key.
#[test]
fn a_provider_this_process_changed_stays_though_another_deleted_it() {
    let home = seeded_with_three();
    let mut deleter = home.load();
    deleter.remove_provider(&named("Slow"));
    deleter.remove_provider(&named("Fast"));
    deleter.remove_provider(&named("Groq"));
    deleter.add_provider(named("Other"), section_at(9));
    deleter.model = Some("Other:m".parse().unwrap());
    persist(&home, &mut deleter);

    let mut mine = {
        // The document of a process that read the file before the deletion.
        let mut cfg = Config {
            model: Some("Groq:m".parse().unwrap()),
            ..Config::default()
        };
        cfg.providers.insert(named("Groq"), section());
        cfg.providers.insert(named("Slow"), section_at(2));
        cfg.providers.insert(named("Fast"), section_at(3));
        cfg.providers_in_file = Some(cfg.providers.keys().cloned().collect());
        cfg
    };
    mine.claim_key_mark(&named("Slow"));
    mine.provider_mut(&named("Slow")).base_url = Some("http://localhost:7/v1".to_string());
    mine.apply_key_change(&named("Fast"), Some(key()));
    persist(&home, &mut mine);

    let saved = home.load();
    assert_eq!(provider_names(&home), ["Fast", "Other", "Slow"]);
    assert!(
        saved.providers[&named("Fast")].has_keyring_secret,
        "entered"
    );
    assert!(!saved.providers[&named("Slow")].has_keyring_secret);
    assert_eq!(
        saved.provider_base_url(&named("Slow")).as_deref(),
        Some("http://localhost:7/v1")
    );
}

/// The selection in a provider that another process deleted is not written
/// back: the file's stands.
#[test]
fn a_selection_in_a_provider_deleted_elsewhere_gives_way_to_the_files() {
    let home = seeded_with_three();
    let mut deleter = home.load();
    let mut stale = home.load();
    stale.model = Some("Slow:m".parse().unwrap());
    deleter.remove_provider(&named("Slow"));
    persist(&home, &mut deleter);

    stale.profile = Some("claude".to_string());
    persist(&home, &mut stale);
    let saved = home.load();
    assert_eq!(saved.model, Some("Groq:m".parse().unwrap()));
    assert!(!saved.providers.contains_key(&named("Slow")));
}

/// Where the merge cannot tell a deletion from lost state it deletes nothing: a
/// document built in code (no record of the file), a file that is gone, and a
/// file with no provider at all (emptied, or torn) leave the document's
/// providers as they always were.
#[test]
fn nothing_is_deleted_without_a_record_of_the_file_or_a_provider_in_it() {
    let home = seeded_with_three();
    // No record: the providers are all this process's own.
    let mut built = Config {
        model: Some("Groq:m".parse().unwrap()),
        ..Config::default()
    };
    built.providers.insert(named("Groq"), section());
    built.providers.insert(named("Mine"), section_at(4));
    assert!(built.providers_in_file.is_none());
    persist(&home, &mut built);
    assert_eq!(provider_names(&home), ["Fast", "Groq", "Mine", "Slow"]);

    // A file with no provider: the document restores its own.
    let mut stale = home.load();
    std::fs::write(home.file(), "profile: claude\n").unwrap();
    stale.model = Some("Groq:m".parse().unwrap());
    persist(&home, &mut stale);
    assert_eq!(provider_names(&home), ["Fast", "Groq", "Mine", "Slow"]);

    // No file: the document is written whole.
    let mut again = home.load();
    std::fs::remove_file(home.file()).unwrap();
    persist(&home, &mut again);
    assert_eq!(provider_names(&home), ["Fast", "Groq", "Mine", "Slow"]);
}

/// A document remembers what the file had when it was read, and after each
/// save: the providers another process added in between are in the base too, so
/// their later deletion elsewhere counts as one.
#[test]
fn a_document_remembers_the_providers_the_file_had() {
    let home = seeded_with_three();
    let doc = home.load();
    let names = |doc: &Config| -> Vec<String> {
        doc.providers_in_file
            .iter()
            .flatten()
            .map(|name| name.as_str().to_string())
            .collect()
    };
    assert_eq!(names(&doc), ["Fast", "Groq", "Slow"]);

    // After a save: what the file has now, other processes' additions too.
    let mut adder = home.load();
    adder.add_provider(named("Added"), section_at(5));
    persist(&home, &mut adder);
    let mut mine = doc;
    persist(&home, &mut mine);
    assert_eq!(names(&mine), ["Added", "Fast", "Groq", "Slow"]);
}

/// The stamp tells two writes of one clock tick apart: the next save's
/// `merged_over` is the stamp the last one left only while nobody wrote in
/// between, though the time is the same.
#[cfg(unix)]
#[test]
fn a_save_tells_another_write_in_the_same_tick_from_the_one_it_left() {
    let home = seeded();
    let mut doc = home.load();
    doc.profile = Some("a".to_string());
    let first = save_config_to_path_settling(&home.file(), &doc, Removal::NONE).unwrap();
    let tick = std::time::UNIX_EPOCH + Duration::from_secs(1000);
    let set_tick = |path: &PathBuf| {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(tick)
            .unwrap();
    };
    set_tick(&home.file());
    let left = stamp_of(&home.file());
    assert_ne!(left, first.written(), "the time was set");

    // Nobody wrote since: the next save found what the last one left.
    doc.profile = Some("b".to_string());
    let second = save_config_to_path_settling(&home.file(), &doc, Removal::NONE).unwrap();
    assert_eq!(second.merged_over(), left);

    // Another writer replaced the file within the same tick.
    set_tick(&home.file());
    let ours = stamp_of(&home.file());
    let mut other = home.load();
    other.profile = Some("theirs".to_string());
    save_config_to_path(&home.file(), &other).unwrap();
    set_tick(&home.file());
    doc.profile = Some("c".to_string());
    let third = save_config_to_path_settling(&home.file(), &doc, Removal::NONE).unwrap();
    assert_eq!(
        third.merged_over().and_then(|stamp| stamp.modified()),
        ours.and_then(|stamp| stamp.modified()),
        "the same time"
    );
    assert_ne!(third.merged_over(), ours, "another file");
}

/// A provider this process deleted and made again, by whatever path (even one
/// that claims nothing), is its own change: another process's deletion does not
/// take it out.
#[test]
fn a_provider_deleted_and_made_again_here_is_kept_though_another_deleted_it() {
    let home = seeded_with_three();
    let mut deleter = home.load();
    let mut mine = home.load();
    deleter.remove_provider(&named("Slow"));
    persist(&home, &mut deleter);

    mine.remove_provider(&named("Slow"));
    mine.providers.insert(named("Slow"), section_at(8));
    persist(&home, &mut mine);
    assert_eq!(provider_names(&home), ["Fast", "Groq", "Slow"]);
    assert_eq!(
        home.load().provider_base_url(&named("Slow")).as_deref(),
        Some("http://localhost:8/v1")
    );
}

/// A file with `providers` (each in a section of its own) and `model`.
fn seeded_with(providers: &[&str], model: &str) -> Home {
    let home = Home::new();
    let mut cfg = Config {
        model: Some(model.parse().unwrap()),
        ..Config::default()
    };
    for (i, name) in providers.iter().enumerate() {
        cfg.providers
            .insert(named(name), section_at(2 + u16::try_from(i).unwrap()));
    }
    persist(&home, &mut cfg);
    home
}

/// What every saved file has: a provider for its model (one that resolves by
/// its legacy name needs no section), and a provider at all.
fn assert_loads_back(home: &Home) {
    let saved = home.load();
    assert!(!saved.providers.is_empty(), "no provider is left");
    if let Some(model) = saved.model {
        assert!(
            saved.providers.contains_key(&model.provider)
                || model.provider.legacy_protocol().is_some(),
            "the model {model} has no provider"
        );
    }
}

/// The fail-safes look at the document before the merge: two processes deleting
/// one provider each, from their own views, must not empty the file between
/// them. The deletion by the other is not applied then, and the provider the
/// model names stays (this is what a save did before deletions were merged).
#[test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn deletions_by_two_processes_never_empty_the_file() {
    let home = seeded_with(&["P", "Q"], "P:m");
    let mut a = home.load();
    let mut b = home.load();

    b.remove_provider(&named("P"));
    b.model = Some("Q:m".parse().unwrap());
    persist(&home, &mut b);
    assert_eq!(provider_names(&home), ["Q"]);

    // From A's view this is an ordinary deletion of a provider that is not the
    // model's.
    a.remove_provider(&named("Q"));
    persist(&home, &mut a);
    assert_loads_back(&home);
    assert_eq!(provider_names(&home), ["P"]);
    assert_eq!(home.load().model, Some("P:m".parse().unwrap()));
}

/// The file's model gives way only to a provider that will exist: A picks `P`,
/// B deletes `P` and picks `Q`, A deletes `Q`. `P` stays with A's pick.
#[test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn a_selection_is_not_replaced_by_a_model_whose_provider_this_save_deletes() {
    let home = seeded_with(&["Groq", "P", "Q"], "Groq:m");
    let mut a = home.load();
    let mut b = home.load();

    a.model = Some("P:m".parse().unwrap());
    persist(&home, &mut a);
    b.remove_provider(&named("P"));
    b.model = Some("Q:m".parse().unwrap());
    persist(&home, &mut b);
    a.remove_provider(&named("Q"));
    persist(&home, &mut a);

    assert_loads_back(&home);
    assert_eq!(provider_names(&home), ["Groq", "P"]);
    assert_eq!(home.load().model, Some("P:m".parse().unwrap()));
}

/// A provider that resolves without a section (`anthropic`) is still there
/// when another process deletes its section: this process's pick of it is kept.
#[test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn a_selection_of_a_provider_that_needs_no_section_is_kept() {
    let home = Home::new();
    let mut cfg = Config {
        model: Some("Groq:m".parse().unwrap()),
        ..Config::default()
    };
    cfg.providers.insert(named("Groq"), section());
    cfg.providers.insert(
        named("anthropic"),
        ProviderConfig {
            protocol: Some(model::BackendProtocol::Anthropic),
            ..ProviderConfig::default()
        },
    );
    persist(&home, &mut cfg);
    let mut a = home.load();
    let mut b = home.load();

    a.model = Some("anthropic:x".parse().unwrap());
    b.remove_provider(&named("anthropic"));
    persist(&home, &mut b);
    persist(&home, &mut a);

    assert_loads_back(&home);
    assert_eq!(home.load().model, Some("anthropic:x".parse().unwrap()));
}

/// A file that kept changing in place while it was read (an editor saving) may
/// be torn: the save is refused, and the file is left as it is. A later save,
/// of a file that reads whole, works.
#[test]
fn a_file_that_kept_changing_while_it_was_read_is_not_written_over() {
    let home = seeded_with_three();
    let mut stale = home.load();
    let mut deleter = home.load();
    deleter.remove_provider(&named("Slow"));
    persist(&home, &mut deleter);
    let before = std::fs::read_to_string(home.file()).unwrap();

    stale.profile = Some("claude".to_string());
    let refused = save_reading(
        &home.file(),
        &stale,
        Removal::NONE,
        Duration::from_secs(1),
        |path| Ok((std::fs::read_to_string(path)?, None)),
    );
    assert!(
        matches!(refused, Err(ConfigError::Io { .. })),
        "{refused:?}"
    );
    assert_eq!(std::fs::read_to_string(home.file()).unwrap(), before);

    persist(&home, &mut stale);
    assert_eq!(provider_names(&home), ["Fast", "Groq"]);
    assert_eq!(home.load().profile.as_deref(), Some("claude"));
}

/// A document that never reloads (a long-running `lulu acp`) holds a provider
/// another process deleted; when that process makes the name anew, at another
/// address and with a key, every later save keeps the file's provider whole,
/// however many there are: the document's old section does not replace it, and
/// its mark is not paired with it. A claim of the document's own ends this.
#[test]
fn a_provider_made_anew_elsewhere_is_the_files_not_the_old_section() {
    let home = seeded_with_three();
    let mut long_running = home.load();
    let mut other = home.load();

    other.remove_provider(&named("Slow"));
    persist(&home, &mut other);
    long_running.profile = Some("a".to_string());
    persist(&home, &mut long_running);
    assert_eq!(provider_names(&home), ["Fast", "Groq"]);

    other.add_provider(named("Slow"), section_at(5));
    other.apply_key_change(&named("Slow"), Some(key()));
    persist(&home, &mut other);

    for round in 0..4 {
        long_running.profile = Some(format!("round {round}"));
        persist(&home, &mut long_running);
        let saved = home.load();
        assert_eq!(
            saved.provider_base_url(&named("Slow")).as_deref(),
            Some("http://localhost:5/v1"),
            "round {round}"
        );
        assert!(saved.providers[&named("Slow")].has_keyring_secret);
        assert_eq!(saved.profile, Some(format!("round {round}")));
    }
    // The document's own section is as it was, unmarked.
    assert_eq!(
        long_running.provider_base_url(&named("Slow")).as_deref(),
        Some("http://localhost:2/v1")
    );
    assert!(!long_running.providers[&named("Slow")].has_keyring_secret);

    // The process re-points it itself: that is its own change, and written.
    long_running.claim_key_mark(&named("Slow"));
    long_running.provider_mut(&named("Slow")).base_url = Some("http://localhost:6/v1".to_string());
    persist(&home, &mut long_running);
    assert_eq!(
        home.load().provider_base_url(&named("Slow")).as_deref(),
        Some("http://localhost:6/v1")
    );
}

/// The same with a model that needs no provider section: nothing but the
/// fail-safe keeps the two deletions from emptying the file.
#[test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn deletions_by_two_processes_never_empty_the_file_whatever_the_model() {
    let home = seeded_with(&["P", "Q"], "anthropic:x");
    let mut a = home.load();
    let mut b = home.load();

    b.remove_provider(&named("P"));
    persist(&home, &mut b);
    a.remove_provider(&named("Q"));
    persist(&home, &mut a);

    assert_loads_back(&home);
    assert_eq!(provider_names(&home), ["P"]);
}
