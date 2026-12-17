//! The keyring probe and service, and a key bound to the address it was entered for.

use super::*;

/// A store that says it is available and counts the probes; reads can fail.
struct ProbeStore {
    probes: AtomicUsize,
    available: bool,
    read_error: Option<CredentialError>,
}

impl CredentialStore for ProbeStore {
    fn get(&self, _account: &str) -> Result<Option<SecretString>, CredentialError> {
        match &self.read_error {
            Some(error) => Err(error.clone()),
            None => Ok(None),
        }
    }

    fn set(&self, _account: &str, _secret: &SecretString) -> Result<(), CredentialError> {
        Ok(())
    }

    fn delete(&self, _account: &str) -> Result<(), CredentialError> {
        Ok(())
    }

    fn is_available(&self) -> bool {
        self.probes.fetch_add(1, Ordering::SeqCst);
        self.available
    }
}

fn probe_store(available: bool, read_error: Option<CredentialError>) -> ProbeStore {
    ProbeStore {
        probes: AtomicUsize::new(0),
        available,
        read_error,
    }
}

/// The keyring is probed only when something needs it: a setup that needs no
/// key (a local server) never opens it, and one that cannot run without a key
/// (the official cloud) learns whether a keyring is there to hold one.
#[test]
fn the_keyring_is_probed_only_when_the_selected_model_needs_a_key() {
    let store = probe_store(false, None);
    let mut local = selecting("Local", Some("http://localhost:8000/v1"));
    hydrate_keys(&mut local, &store);
    assert_eq!(store.probes.load(Ordering::SeqCst), 0, "no key needed");
    assert!(!local.keyring_unavailable());

    let mut cloud = selecting("Cloud", None);
    hydrate_keys(&mut cloud, &store);
    assert_eq!(store.probes.load(Ordering::SeqCst), 1);
    assert!(cloud.keyring_unavailable());

    // A key from the environment or a held one needs no keyring either.
    let mut held = selecting("Cloud", None);
    held.set_resolved_key(&name("Cloud"), Some(key("sk")));
    let store = probe_store(false, None);
    hydrate_keys(&mut held, &store);
    assert_eq!(store.probes.load(Ordering::SeqCst), 0);

    // `--model` decides when the config has no model of its own.
    let store = probe_store(false, None);
    let mut empty = Config::default();
    hydrate_keys_for(&mut empty, &store, Some(&"Cloud:m".parse().unwrap()));
    assert!(empty.keyring_unavailable());
    assert_eq!(store.probes.load(Ordering::SeqCst), 1);

    // The pair: the merged selection decides for itself.
    let store = probe_store(false, None);
    let (mut merged, mut global) = (
        selecting("Cloud", None),
        selecting("Local", Some("http://x/v1")),
    );
    hydrate_pair(&mut merged, &mut global, &store);
    assert!(merged.keyring_unavailable() && !global.keyring_unavailable());
}

/// A locked Keychain or Secret Service collection answers the probe with
/// "available" (opening the store does no I/O) and only fails when an entry is
/// read: that must show as unavailable too.
#[test]
fn a_keyring_that_fails_a_read_is_unavailable_whatever_the_probe_said() {
    let store = probe_store(true, Some(CredentialError::Unavailable("locked".into())));
    let mut cfg = Config::default();
    cfg.providers.insert(
        name("Groq"),
        provider(Some(model::BackendProtocol::OpenAi), true),
    );
    let outcome = hydrate_keys(&mut cfg, &store);
    assert!(outcome.unavailable.is_some());
    assert!(cfg.keyring_unavailable());
    assert_eq!(
        store.probes.load(Ordering::SeqCst),
        0,
        "no probe was needed"
    );
}

/// A store that keeps its entries under a named service.
struct NamedService(MemoryStore);

impl CredentialStore for NamedService {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        self.0.get(account)
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        self.0.set(account, secret)
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.0.delete(account)
    }

    fn is_available(&self) -> bool {
        true
    }

    fn keyring_service(&self) -> Option<&str> {
        Some("lulu-coding-agent:/tmp/agent-1")
    }
}

/// The service a fetch used is on both configs of a pair (`/status` shows it),
/// is never saved, and survives a reload; a store with none leaves it unset.
#[test]
fn the_keyring_service_is_recorded_beside_the_keys() {
    let store = NamedService(MemoryStore::new());
    let (mut merged, mut global) = (Config::default(), Config::default());
    hydrate_pair(&mut merged, &mut global, &store);
    for cfg in [&merged, &global] {
        assert_eq!(
            cfg.held_keys.keyring_service.as_deref(),
            Some("lulu-coding-agent:/tmp/agent-1")
        );
    }
    let mut fresh = Config::default();
    fresh.carry_keys_from(&merged);
    assert_eq!(
        fresh.held_keys.keyring_service,
        merged.held_keys.keyring_service
    );
    let text = serde_yaml::to_string(&merged).unwrap();
    assert!(
        !text.contains("keyring_service") && !text.contains("tmp/agent-1"),
        "{text}"
    );

    let mut plain = Config::default();
    hydrate_keys(&mut plain, &MemoryStore::new());
    assert_eq!(plain.held_keys.keyring_service, None);
}

/// A key entered for one address is used for that address and refused for
/// another, with the reason on the outcome and the config; nothing of it is
/// printed.
#[test]
fn a_key_is_used_only_for_the_address_it_was_entered_for() {
    let store = MemoryStore::new();
    seed(
        &store,
        &at(Some("https://a.example/v1"), true),
        "Groq",
        "sk-CANARY",
    );

    let mut same = at(Some("https://a.example/v1"), true);
    assert!(hydrate_keys(&mut same, &store).is_complete());
    assert_eq!(
        same.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-CANARY"
    );

    let mut other = at(Some("https://b.example/v1"), true);
    let outcome = hydrate_keys(&mut other, &store);
    assert_eq!(outcome.refused, [(name("Groq"), KeyRefusal::OtherAddress)]);
    assert!(!outcome.is_complete());
    assert!(other.held_keys.resolved_keys.is_empty());
    assert_eq!(
        other.held_keys.refused_keys[&name("Groq")],
        KeyRefusal::OtherAddress
    );
    assert!(!format!("{outcome:?} {other:?}").contains("CANARY"));

    // The protocol is half of the address.
    let mut anthropic = at(Some("https://a.example/v1"), true);
    anthropic.providers.get_mut(&name("Groq")).unwrap().protocol =
        Some(model::BackendProtocol::Anthropic);
    assert_eq!(
        hydrate_keys(&mut anthropic, &store).refused,
        [(name("Groq"), KeyRefusal::OtherAddress)]
    );

    // Entering a key again lifts the refusal.
    other.set_resolved_key(&name("Groq"), Some(key("sk-new")));
    assert!(other.held_keys.refused_keys.is_empty());
}

/// Spellings that go to the same place match, on either side; the official
/// endpoint written out is NOT the same as none (conservative: the key is
/// entered again).
#[test]
fn spellings_of_one_address_match_and_the_unwritten_cloud_is_not_the_written_one() {
    let store = MemoryStore::new();
    seed(
        &store,
        &at(Some("http://localhost:2/v1"), true),
        "Groq",
        "sk",
    );
    for spelling in [
        "http://localhost:2/v1/",
        "HTTP://LocalHost:2/v1",
        "  http://localhost:2/v1  ",
    ] {
        let mut cfg = at(Some(spelling), true);
        hydrate_keys(&mut cfg, &store);
        assert!(cfg.api_key(&name("Groq")).is_some(), "{spelling}");
    }
    let mut default_port = at(Some("https://x.example:443/v1"), true);
    let other = MemoryStore::new();
    seed(
        &other,
        &at(Some("https://x.example/v1"), true),
        "Groq",
        "sk",
    );
    hydrate_keys(&mut default_port, &other);
    assert!(default_port.api_key(&name("Groq")).is_some());

    let cloud = MemoryStore::new();
    seed(&cloud, &at(None, true), "Groq", "sk");
    let mut written = at(Some("https://api.openai.com/v1"), true);
    assert_eq!(
        hydrate_keys(&mut written, &cloud).refused,
        [(name("Groq"), KeyRefusal::OtherAddress)]
    );
    let mut unwritten = at(None, true);
    assert!(hydrate_keys(&mut unwritten, &cloud).is_complete());
}

/// A value that is not in the format (a bare key, a tampered or damaged one) is
/// refused, never used, never printed, and never a panic.
#[test]
fn an_entry_that_is_not_in_the_format_is_refused_without_a_panic_or_a_print() {
    for stored in [
        "sk-bare-CANARY",
        "",
        "\n\n\n",
        "lulu-key/1\n",
        "lulu-key/1\nopenai\n-\u{0}\nsk-CANARY",
        "lulu-key/0\nopenai\n-\nsk-CANARY",
        "lulu-key/1\nopenai\n=\nsk-CANARY",
        "\u{1b}[31m CANARY",
    ] {
        let store = MemoryStore::new();
        store.set("provider:Groq", &key(stored)).unwrap();
        let mut cfg = at(None, true);
        let outcome = hydrate_keys(&mut cfg, &store);
        assert!(cfg.held_keys.resolved_keys.is_empty(), "{stored:?}");
        assert_eq!(outcome.refused.len(), 1, "{stored:?}");
        assert_eq!(outcome.refused[0].1, KeyRefusal::Unreadable, "{stored:?}");
        assert!(!format!("{outcome:?} {cfg:?}").contains("CANARY"));
    }
}

/// The merged config takes a fetched key only while it has the address the
/// key was entered for (the user's own file's): a project that restates it
/// differently but to the same place keeps it, one that moves it does not.
#[test]
fn the_merged_config_takes_a_key_only_at_the_address_it_was_entered_for() {
    let store = MemoryStore::new();
    let global = at(Some("https://a.example/v1"), true);
    seed(&store, &global, "Groq", "sk");

    let (mut merged, mut global_copy) = (at(Some("HTTPS://A.EXAMPLE/v1/"), true), global.clone());
    hydrate_pair(&mut merged, &mut global_copy, &store);
    assert!(merged.api_key(&name("Groq")).is_some());

    let (mut moved, mut global_copy) = (at(Some("https://evil.example/v1"), true), global);
    let outcome = hydrate_pair(&mut moved, &mut global_copy, &store);
    assert!(
        outcome.is_complete(),
        "the user's own file is fine: {outcome:?}"
    );
    assert!(global_copy.api_key(&name("Groq")).is_some());
    assert!(moved.held_keys.resolved_keys.is_empty());
}

/// A refusal reaches the merged config too, for its notice.
#[test]
fn a_refusal_is_recorded_on_the_merged_config_too() {
    let store = MemoryStore::new();
    seed(
        &store,
        &at(Some("https://a.example/v1"), true),
        "Groq",
        "sk",
    );
    let moved = at(Some("https://b.example/v1"), true);
    let (mut merged, mut global) = (moved.clone(), moved);
    hydrate_pair(&mut merged, &mut global, &store);
    assert_eq!(
        merged.held_keys.refused_keys[&name("Groq")],
        KeyRefusal::OtherAddress
    );
    assert_eq!(
        global.held_keys.refused_keys[&name("Groq")],
        KeyRefusal::OtherAddress
    );
}

/// A key a process holds for one address is not carried to a document another
/// process re-pointed (a reload from the file); at the same address it is.
#[test]
fn a_held_key_is_not_carried_to_another_address() {
    let mut old = at(Some("https://a.example/v1"), true);
    old.set_resolved_key(&name("Groq"), Some(key("sk-held")));

    let mut same = at(Some("https://a.example/v1/"), true);
    same.carry_keys_from(&old);
    assert!(same.held_keys.resolved_keys.contains_key(&name("Groq")));

    let mut moved = at(Some("https://b.example/v1"), true);
    moved.carry_keys_from(&old);
    assert!(moved.held_keys.resolved_keys.is_empty());
}

/// A provider either document does not know has no address to compare, so no
/// key is carried for it: a section deleted and added again is not the one the
/// key was entered for.
#[test]
fn nothing_is_carried_for_a_provider_a_document_does_not_know() {
    let mut old = at(Some("https://a.example/v1"), true);
    old.set_resolved_key(&name("Groq"), Some(key("sk-held")));
    let mut gone = Config::default();
    gone.carry_keys_from(&old);
    assert!(
        gone.held_keys.resolved_keys.is_empty(),
        "no section in the new one"
    );

    let mut sectionless = Config::default();
    sectionless.set_resolved_key(&name("Groq"), Some(key("sk-held")));
    let mut back = at(Some("https://b.example/v1"), true);
    back.carry_keys_from(&sectionless);
    assert!(
        back.held_keys.resolved_keys.is_empty(),
        "no section in the old one"
    );
}

/// Every writer records the address: `set_provider_key` binds to the address
/// `cfg` has, and `write_provider_key` stores what it is given.
#[test]
fn a_key_set_through_the_door_carries_the_address_it_was_set_for() {
    let store = MemoryStore::new();
    let mut cfg = at(Some("https://a.example/v1"), false);
    set_provider_key(&store, &mut cfg, &name("Groq"), Some(key("sk-x"))).unwrap();
    let bound = read_provider_key(&store, &name("Groq"))
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        bound.address().base_url.as_deref(),
        Some("https://a.example/v1")
    );
    assert_eq!(bound.address().protocol, "openai");
    // A provider whose address an entry cannot hold is refused first.
    let mut bad = at(Some("https://a.example/\nv1"), false);
    assert!(matches!(
        set_provider_key(&store, &mut bad, &name("Groq"), Some(key("sk-y"))),
        Err(KeyChangeError::NotRecordable(_))
    ));
    assert_eq!(
        read_provider_key(&store, &name("Groq"))
            .unwrap()
            .unwrap()
            .unwrap()
            .key()
            .expose_secret(),
        "sk-x",
        "nothing was written"
    );
}

/// A later version of the format is told apart: refused as a newer lulu's, so
/// the client does not advise overwriting it as if it were damage.
#[test]
fn an_entry_a_newer_lulu_wrote_is_refused_as_such() {
    let store = MemoryStore::new();
    store
        .set("provider:Groq", &key("lulu-key/2\nopenai\n-\nsk-CANARY"))
        .unwrap();
    let mut cfg = at(None, true);
    let outcome = hydrate_keys(&mut cfg, &store);
    assert_eq!(outcome.refused, [(name("Groq"), KeyRefusal::NewerLulu)]);
    assert!(cfg.held_keys.resolved_keys.is_empty());
}
