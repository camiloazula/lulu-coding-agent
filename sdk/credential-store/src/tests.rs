use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use keyring_core::api::CredentialStore as PlatformStore;
use keyring_core::api::{Credential, CredentialApi, CredentialStoreApi};
use poisoned_lock::RecoverPoisonedLock;
use secrecy::{ExposeSecret, SecretString};

use super::*;
use crate::keyring_store::classify;

mod bound_keys;
mod os_keyring;
mod scripted_backend;

fn secret(value: &str) -> SecretString {
    SecretString::from(value.to_string())
}

fn exposed(found: Option<SecretString>) -> Option<String> {
    found.map(|secret| secret.expose_secret().to_string())
}

/// The contract every store keeps, written once against the trait: the
/// in-memory store and a scripted backend run it always, the OS keyring
/// (`#[ignore]`d) on a machine with one. `accounts` are the entries it may
/// create; it leaves none behind.
fn contract(store: &dyn CredentialStore, accounts: [&str; 2]) {
    let [first, second] = accounts;
    assert!(store.is_available());

    // A missing entry is `Ok(None)`, never an error; deleting it is `Ok`.
    assert_eq!(exposed(store.get(first).unwrap()), None);
    store.delete(first).unwrap();

    // Round trip, then overwrite.
    store.set(first, &secret("one")).unwrap();
    assert_eq!(exposed(store.get(first).unwrap()), Some("one".to_string()));
    store.set(first, &secret("two")).unwrap();
    assert_eq!(exposed(store.get(first).unwrap()), Some("two".to_string()));

    // Entries are independent.
    store.set(second, &secret("other")).unwrap();
    assert_eq!(exposed(store.get(first).unwrap()), Some("two".to_string()));
    assert_eq!(
        exposed(store.get(second).unwrap()),
        Some("other".to_string())
    );

    // Delete, then get is `Ok(None)`; deleting again is still `Ok`.
    store.delete(first).unwrap();
    assert_eq!(exposed(store.get(first).unwrap()), None);
    store.delete(first).unwrap();
    assert_eq!(
        exposed(store.get(second).unwrap()),
        Some("other".to_string()),
        "deleting one entry leaves the other"
    );
    store.delete(second).unwrap();
    assert_eq!(exposed(store.get(second).unwrap()), None);

    // A secret is kept exactly: empty, awkward characters, and key-sized.
    for value in ["", "sk-live \u{1f511} \"quoted\" \n tail", &"k".repeat(200)] {
        store.set(first, &secret(value)).unwrap();
        assert_eq!(exposed(store.get(first).unwrap()), Some(value.to_string()));
    }
    store.delete(first).unwrap();
}

#[test]
fn the_memory_store_keeps_the_contract() {
    contract(&MemoryStore::new(), ["provider:a", "provider:b"]);
}

#[test]
fn two_memory_stores_do_not_see_each_others_entries() {
    let (first, second) = (MemoryStore::new(), MemoryStore::new());
    first.set("provider:x", &secret("only-in-a")).unwrap();
    assert_eq!(exposed(second.get("provider:x").unwrap()), None);
}

#[test]
fn an_unavailable_store_says_so_on_every_call() {
    let store = MemoryStore::unavailable();
    assert!(!store.is_available());
    assert!(matches!(
        store.get("provider:a"),
        Err(CredentialError::Unavailable(_))
    ));
    assert!(matches!(
        store.set("provider:a", &secret("k")),
        Err(CredentialError::Unavailable(_))
    ));
    assert!(matches!(
        store.delete("provider:a"),
        Err(CredentialError::Unavailable(_))
    ));
}

#[test]
fn the_account_of_a_provider_is_provider_colon_name() {
    assert_eq!(provider_account("Groq"), "provider:Groq");
    assert_eq!(provider_account("Local Ollama"), "provider:Local Ollama");
    assert_eq!(DEFAULT_SERVICE, "lulu-coding-agent");
}

/// A server's secret is kept per variable, so one server can hold several,
/// and the account reads back to its server and variable whatever the
/// server's name holds (a plugin's `/`, a user's `:`).
#[test]
fn the_account_of_a_server_secret_names_the_server_and_the_variable() {
    assert_eq!(
        mcp_server_account("lulu-tavily/lulu-tavily", "TAVILY_API_KEY"),
        "mcp:lulu-tavily/lulu-tavily:TAVILY_API_KEY"
    );
    assert_ne!(
        mcp_server_account("github", "GITHUB_TOKEN"),
        mcp_server_account("github", "GITHUB_HOST_TOKEN")
    );
    for (server, env) in [
        ("lulu-tavily/lulu-tavily", "TAVILY_API_KEY"),
        ("odd:name", "TOKEN"),
        ("with space", "_A1"),
    ] {
        assert_eq!(
            parse_mcp_server_account(&mcp_server_account(server, env)),
            Some((server, env))
        );
    }
    for not_one in [
        "provider:Groq",
        "mcp:",
        "mcp::TOKEN",
        "mcp:server",
        "mcp:server:",
        "mcp:server:1TOKEN",
        "mcp:server:NOT-A-NAME",
    ] {
        assert_eq!(parse_mcp_server_account(not_one), None, "{not_one}");
    }
}

/// No type here prints a secret: not the stores, not their errors, not the
/// secret itself.
#[test]
fn debug_never_prints_a_secret() {
    const LEAK: &str = "sk-LEAK-CANARY-0123456789";
    let store = MemoryStore::new();
    store.set("provider:a", &secret(LEAK)).unwrap();
    let found = store.get("provider:a").unwrap();
    let keyring = KeyringStore::new("lulu-coding-agent-debug-test");
    for text in [
        format!("{store:?}"),
        format!("{keyring:?}"),
        format!("{found:?}"),
        format!("{:?}", secret(LEAK)),
        format!("{:?}", MemoryStore::unavailable()),
        format!("{:?}", CredentialError::Backend("boom".into())),
    ] {
        assert!(!text.contains(LEAK), "{text}");
    }
    assert!(format!("{store:?}").contains("entries: 1"));
    assert!(format!("{keyring:?}").contains("lulu-coding-agent-debug-test"));
}

/// Panics on another thread while it holds `lock`, so the lock is poisoned.
fn poison<T: Send>(lock: &Mutex<T>) {
    std::thread::scope(|scope| {
        let holder = scope.spawn(|| {
            let _held = lock.lock();
            std::panic::resume_unwind(Box::new("the holder fails"));
        });
        assert!(holder.join().is_err(), "the holder panicked");
    });
    assert!(lock.is_poisoned());
}

/// A thread that panicked while it held the memory store's lock changes
/// nothing for the next call: every call answers as it would have.
#[test]
fn a_memory_store_whose_lock_is_poisoned_answers_as_before() {
    let store = MemoryStore::new();
    store.set("provider:kept", &secret("k")).unwrap();
    poison(&store.entries);
    contract(&store, ["provider:a", "provider:b"]);
    assert_eq!(
        exposed(store.get("provider:kept").unwrap()),
        Some("k".to_string())
    );
    assert_eq!(
        store.accounts().unwrap(),
        Some(vec!["provider:kept".to_string()])
    );
    assert!(format!("{store:?}").contains("entries: 1"));
}

/// The same for the keyring store's open backend: it is kept, and reset after
/// a failure, as if no holder had panicked.
#[test]
fn a_keyring_store_whose_lock_is_poisoned_answers_as_before() {
    let (store, _, opens) = fake_keyring(0);
    store.set("provider:kept", &secret("k")).unwrap();
    poison(&store.backend);
    contract(&store, ["provider:a", "provider:b"]);
    assert_eq!(
        exposed(store.get("provider:kept").unwrap()),
        Some("k".to_string())
    );
    assert_eq!(opens.load(Ordering::SeqCst), 1, "the open store is kept");
    store.delete("provider:kept").unwrap();
}

// --- A scripted backend ---------------------------------------------------
// `KeyringStore`'s own logic (missing entries, errors, reopening, duplicates)
// runs against a fake platform store that keeps entries in memory and fails
// when told to.

type Failure = Box<dyn FnOnce() -> keyring_core::Error + Send>;

#[derive(Default)]
struct Shared {
    secrets: Mutex<HashMap<(String, String), Vec<u8>>>,
    failures: Mutex<VecDeque<Failure>>,
    /// Entries `set_secret`, `get_secret` or `delete_credential` reports as
    /// `Ambiguous`, once (the first such call takes them).
    duplicates: Mutex<Vec<(String, String)>>,
    /// The fake platform has no search (the default of a store that does not
    /// provide one): `search` answers `NotSupportedByStore`.
    no_search: std::sync::atomic::AtomicBool,
    /// The fake platform ignores the search spec and returns every entry.
    sloppy_search: std::sync::atomic::AtomicBool,
}

impl Shared {
    fn fail_next(&self, failure: impl FnOnce() -> keyring_core::Error + Send + 'static) {
        self.failures.lock().unwrap().push_back(Box::new(failure));
    }

    fn scripted(&self) -> keyring_core::Result<()> {
        match self.failures.lock().unwrap().pop_front() {
            Some(failure) => Err(failure()),
            None => Ok(()),
        }
    }

    /// `Ambiguous`, once, when duplicates were scripted: the entries the
    /// platform would list for the account.
    fn ambiguity(self: &Arc<Self>) -> keyring_core::Result<()> {
        let duplicates = std::mem::take(&mut *self.duplicates.lock().unwrap());
        if duplicates.is_empty() {
            return Ok(());
        }
        let entries = duplicates
            .into_iter()
            .map(|key| {
                keyring_core::Entry::new_with_credential(Arc::new(FakeCred {
                    key,
                    shared: Arc::clone(self),
                }))
            })
            .collect();
        Err(keyring_core::Error::Ambiguous(entries))
    }

    fn keys(&self) -> Vec<(String, String)> {
        let mut keys: Vec<_> = self.secrets.lock().unwrap().keys().cloned().collect();
        keys.sort();
        keys
    }
}

struct FakeCred {
    key: (String, String),
    shared: Arc<Shared>,
}

impl CredentialApi for FakeCred {
    fn set_secret(&self, secret: &[u8]) -> keyring_core::Result<()> {
        self.shared.scripted()?;
        self.shared.ambiguity()?;
        self.shared
            .secrets
            .lock()
            .unwrap()
            .insert(self.key.clone(), secret.to_vec());
        Ok(())
    }

    fn get_secret(&self) -> keyring_core::Result<Vec<u8>> {
        self.shared.scripted()?;
        self.shared.ambiguity()?;
        let secrets = self.shared.secrets.lock().unwrap();
        secrets
            .get(&self.key)
            .cloned()
            .ok_or(keyring_core::Error::NoEntry)
    }

    fn delete_credential(&self) -> keyring_core::Result<()> {
        self.shared.scripted()?;
        self.shared.ambiguity()?;
        match self.shared.secrets.lock().unwrap().remove(&self.key) {
            Some(_) => Ok(()),
            None => Err(keyring_core::Error::NoEntry),
        }
    }

    fn get_credential(&self) -> keyring_core::Result<Option<Arc<Credential>>> {
        Ok(None)
    }

    fn get_specifiers(&self) -> Option<(String, String)> {
        Some(self.key.clone())
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

struct FakeStore {
    shared: Arc<Shared>,
}

impl CredentialStoreApi for FakeStore {
    fn vendor(&self) -> String {
        "fake-store".to_string()
    }

    fn id(&self) -> String {
        "fake-store-1".to_string()
    }

    fn build(
        &self,
        service: &str,
        user: &str,
        _modifiers: Option<&HashMap<&str, &str>>,
    ) -> keyring_core::Result<keyring_core::Entry> {
        Ok(keyring_core::Entry::new_with_credential(Arc::new(
            FakeCred {
                key: (service.to_string(), user.to_string()),
                shared: Arc::clone(&self.shared),
            },
        )))
    }

    /// Like the real stores: the `service` key matches a service, and the
    /// entries found are named by their specifiers.
    fn search(&self, spec: &HashMap<&str, &str>) -> keyring_core::Result<Vec<keyring_core::Entry>> {
        self.shared.scripted()?;
        if self.shared.no_search.load(Ordering::SeqCst) {
            return Err(keyring_core::Error::NotSupportedByStore("no search".into()));
        }
        if spec.keys().any(|key| *key != "service") {
            return Err(keyring_core::Error::Invalid(
                "spec".into(),
                "only `service`".into(),
            ));
        }
        let secrets = self.shared.secrets.lock().unwrap();
        Ok(secrets
            .keys()
            .filter(|(service, _)| {
                self.shared.sloppy_search.load(Ordering::SeqCst)
                    || spec.get("service").is_none_or(|wanted| wanted == service)
            })
            .map(|key| {
                keyring_core::Entry::new_with_credential(Arc::new(FakeCred {
                    key: key.clone(),
                    shared: Arc::clone(&self.shared),
                }))
            })
            .collect())
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// A keyring store over the fake backend; `opens` counts how often it is
/// opened, and the first `refusals` opens fail as `Unavailable`.
fn fake_keyring(refusals: usize) -> (KeyringStore, Arc<Shared>, Arc<AtomicUsize>) {
    let shared = Arc::new(Shared::default());
    let opens = Arc::new(AtomicUsize::new(0));
    let (backend, counter) = (Arc::clone(&shared), Arc::clone(&opens));
    let store = KeyringStore::with_opener(
        "lulu-coding-agent-fake",
        Box::new(move || {
            if counter.fetch_add(1, Ordering::SeqCst) < refusals {
                return Err(CredentialError::Unavailable("no service yet".to_string()));
            }
            let store: Arc<PlatformStore> = Arc::new(FakeStore {
                shared: Arc::clone(&backend),
            });
            Ok(store)
        }),
    );
    (store, shared, opens)
}

// --- The real OS keyring --------------------------------------------------
// These need a logged-in desktop session (a Keychain that may prompt, a
// running Secret Service). Run them by hand:
//   cargo test -p credential-store -- --ignored

/// A service name no other run uses, so a test never touches lulu's own entries.
fn test_service(tag: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!(
        "lulu-coding-agent-test-{tag}-{}-{nanos}",
        std::process::id()
    )
}
