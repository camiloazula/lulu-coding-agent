#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use keyring_core::api::{Credential, CredentialApi, CredentialStoreApi};

use super::*;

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
    let (a, b) = (MemoryStore::new(), MemoryStore::new());
    a.set("provider:x", &secret("only-in-a")).unwrap();
    assert_eq!(exposed(b.get("provider:x").unwrap()), None);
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

#[test]
fn the_keyring_store_keeps_the_contract_over_a_scripted_backend() {
    let (store, shared, _) = fake_keyring(0);
    contract(&store, ["provider:a", "provider:b"]);
    assert!(
        shared.keys().is_empty(),
        "the contract leaves nothing behind"
    );

    // Entries are kept under the store's own service.
    store.set("provider:a", &secret("k")).unwrap();
    assert_eq!(
        shared.keys(),
        [(
            "lulu-coding-agent-fake".to_string(),
            "provider:a".to_string()
        )]
    );
    assert_eq!(store.service(), "lulu-coding-agent-fake");
    assert_eq!(store.backend_name().as_deref(), Ok("fake-store"));
}

/// A store that could not be opened says so on every call, is not asked again
/// until [`RETRY_AFTER`] has passed, and is then tried afresh: a Secret
/// Service started later is found.
#[test]
fn a_failed_open_is_remembered_then_tried_again() {
    let (store, _, opens) = fake_keyring(1);
    assert!(!store.is_available());
    assert!(matches!(
        store.get("provider:a"),
        Err(CredentialError::Unavailable(_))
    ));
    assert!(matches!(
        store.set("provider:a", &secret("k")),
        Err(CredentialError::Unavailable(_))
    ));
    assert_eq!(opens.load(Ordering::SeqCst), 1, "not asked again at once");

    // Age the failure past the retry interval.
    {
        let mut backend = store.backend.lock().unwrap_or_else(PoisonError::into_inner);
        let (_, error) = backend.failure.take().expect("a remembered failure");
        let aged = Instant::now()
            .checked_sub(RETRY_AFTER + Duration::from_secs(1))
            .expect("an instant in the past");
        backend.failure = Some((aged, error));
    }
    assert!(store.is_available(), "the second open succeeds");
    assert_eq!(opens.load(Ordering::SeqCst), 2);
    store.set("provider:a", &secret("k")).unwrap();
    assert_eq!(
        exposed(store.get("provider:a").unwrap()),
        Some("k".to_string())
    );
    assert_eq!(opens.load(Ordering::SeqCst), 2, "an open store is kept");
}

/// An operation that fails drops the open store, so a daemon that restarted
/// is reopened by the next call instead of failing for the life of the
/// process.
#[test]
fn a_failed_operation_reopens_the_store_next_time() {
    let (store, shared, opens) = fake_keyring(0);
    store.set("provider:a", &secret("k")).unwrap();
    assert_eq!(opens.load(Ordering::SeqCst), 1);

    shared.fail_next(|| keyring_core::Error::PlatformFailure("connection reset".into()));
    assert!(matches!(
        store.get("provider:a"),
        Err(CredentialError::Backend(_))
    ));
    assert_eq!(
        exposed(store.get("provider:a").unwrap()),
        Some("k".to_string())
    );
    assert_eq!(opens.load(Ordering::SeqCst), 2);

    // A missing entry is not a failure and keeps the store.
    store.delete("provider:a").unwrap();
    assert_eq!(exposed(store.get("provider:a").unwrap()), None);
    assert_eq!(opens.load(Ordering::SeqCst), 2);
}

/// Two items answering to one account (the Secret Service may hold a second
/// from another collection or tool) are all forgotten, or the account could
/// never be cleared.
#[test]
fn delete_forgets_every_item_an_account_resolves_to() {
    let (store, shared, _) = fake_keyring(0);
    let service = "lulu-coding-agent-fake".to_string();
    store.set("provider:a", &secret("k")).unwrap();
    shared.secrets.lock().unwrap().insert(
        (service.clone(), "provider:a-twin".to_string()),
        b"twin".to_vec(),
    );
    *shared.duplicates.lock().unwrap() = vec![
        (service.clone(), "provider:a".to_string()),
        (service, "provider:a-twin".to_string()),
    ];
    store.delete("provider:a").unwrap();
    assert!(shared.keys().is_empty(), "{:?}", shared.keys());
}

/// A store that was unavailable for one call is opened again for the next:
/// a daemon that went away and came back is found.
#[test]
fn an_unavailable_operation_reopens_the_store_next_time() {
    let (store, shared, opens) = fake_keyring(0);
    store.set("provider:a", &secret("k")).unwrap();
    shared.fail_next(|| keyring_core::Error::NoStorageAccess("the keychain is locked".into()));
    assert!(matches!(
        store.get("provider:a"),
        Err(CredentialError::Unavailable(_))
    ));
    assert_eq!(
        exposed(store.get("provider:a").unwrap()),
        Some("k".to_string())
    );
    assert_eq!(opens.load(Ordering::SeqCst), 2);
}

/// The downcast in each platform's error rules needs the exact error type the
/// store boxes, so the lockfile must hold ONE version of each crate the rules
/// name: a second one would make every typed rule silently stop matching
/// (`deny.toml` allows duplicate versions, so nothing else would notice).
#[test]
fn one_version_of_each_crate_whose_errors_are_downcast() {
    let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock"))
        .expect("the workspace lockfile")
        // A Windows checkout may have CRLF line endings.
        .replace("\r\n", "\n");
    for name in ["security-framework", "secret-service"] {
        let versions = lock
            .matches(&format!("[[package]]\nname = \"{name}\"\n"))
            .count();
        assert_eq!(
            versions, 1,
            "{name} must have exactly one version in Cargo.lock"
        );
    }
}

/// `set` keeps its "replacing what was there" contract when two items answer
/// to the account: it forgets them all, then writes once.
#[test]
fn set_replaces_every_item_an_account_resolves_to() {
    let (store, shared, _) = fake_keyring(0);
    let service = "lulu-coding-agent-fake".to_string();
    shared.secrets.lock().unwrap().insert(
        (service.clone(), "provider:a-twin".to_string()),
        b"old".to_vec(),
    );
    *shared.duplicates.lock().unwrap() = vec![
        (service.clone(), "provider:a".to_string()),
        (service.clone(), "provider:a-twin".to_string()),
    ];
    store.set("provider:a", &secret("fresh")).unwrap();
    assert_eq!(shared.keys(), [(service, "provider:a".to_string())]);
    assert_eq!(
        exposed(store.get("provider:a").unwrap()),
        Some("fresh".to_string())
    );
}

/// `get` with two items answering to the account is a `Backend` failure (it
/// cannot say which is meant), and `delete` then clears the account.
#[test]
fn get_on_duplicate_items_fails_and_delete_clears_them() {
    let (store, shared, _) = fake_keyring(0);
    let service = "lulu-coding-agent-fake".to_string();
    store.set("provider:a", &secret("k")).unwrap();
    shared.secrets.lock().unwrap().insert(
        (service.clone(), "provider:a-twin".to_string()),
        b"twin".to_vec(),
    );
    let twins = vec![
        (service.clone(), "provider:a".to_string()),
        (service, "provider:a-twin".to_string()),
    ];
    *shared.duplicates.lock().unwrap() = twins.clone();
    assert!(matches!(
        store.get("provider:a"),
        Err(CredentialError::Backend(_))
    ));
    *shared.duplicates.lock().unwrap() = twins;
    store.delete("provider:a").unwrap();
    assert!(shared.keys().is_empty(), "{:?}", shared.keys());
}

/// A refusal by the user says the connection is fine: it keeps the open
/// store. A backend failure does not.
#[test]
fn only_a_failure_that_may_mean_a_lost_connection_reopens_the_store() {
    let (store, shared, opens) = fake_keyring(0);
    store.set("provider:a", &secret("k")).unwrap();
    shared.fail_next(|| keyring_core::Error::NoStorageAccess("user canceled".into()));
    assert!(matches!(
        store.get("provider:a"),
        Err(CredentialError::Denied(_))
    ));
    assert_eq!(opens.load(Ordering::SeqCst), 1, "a refusal keeps the store");
}

#[test]
fn a_backend_refusal_is_reported_not_swallowed() {
    let (store, shared, _) = fake_keyring(0);
    shared.fail_next(|| keyring_core::Error::NoStorageAccess("the keychain is locked".into()));
    assert!(matches!(
        store.set("provider:a", &secret("k")),
        Err(CredentialError::Unavailable(_))
    ));
    shared.fail_next(|| keyring_core::Error::NoStorageAccess("user canceled".into()));
    assert!(matches!(
        store.delete("provider:a"),
        Err(CredentialError::Denied(_))
    ));
    shared.fail_next(|| keyring_core::Error::BadEncoding(b"sk-secret-bytes".to_vec()));
    let error = store.get("provider:a").expect_err("not UTF-8");
    assert!(matches!(error, CredentialError::Backend(_)));
    assert!(!error.to_string().contains("sk-secret"), "{error}");
    // Fixed words, not the backend's: they pin the branch that wipes the bytes.
    assert_eq!(error.reason(), "the stored secret is not valid UTF-8");
    shared.fail_next(|| {
        keyring_core::Error::BadDataFormat(b"sk-secret-bytes".to_vec(), "garbled".into())
    });
    let error = store.get("provider:a").expect_err("not the store's format");
    assert!(matches!(error, CredentialError::Backend(_)));
    assert!(!error.to_string().contains("sk-secret"), "{error}");
    assert_eq!(
        error.reason(),
        "the stored secret is not in the format the store expects"
    );
}

// --- Error classification -------------------------------------------------

fn platform_error(text: &str) -> Box<dyn std::error::Error + Send + Sync> {
    text.into()
}

/// An error nobody typed is told by its words; the cases the ticket names.
#[test]
fn untyped_backend_errors_are_classified_by_their_words() {
    use keyring_core::Error as E;
    let unavailable = |error| matches!(classify(error), CredentialError::Unavailable(_));
    let denied = |error| matches!(classify(error), CredentialError::Denied(_));
    let backend = |error| matches!(classify(error), CredentialError::Backend(_));

    assert!(unavailable(E::NoDefaultStore));
    assert!(unavailable(E::NoStorageAccess(platform_error(
        "the keychain is locked"
    ))));
    assert!(unavailable(E::PlatformFailure(platform_error(
        "The name org.freedesktop.secrets was not provided by any .service files"
    ))));
    assert!(unavailable(E::PlatformFailure(platform_error(
        "User interaction is not allowed."
    ))));
    assert!(denied(E::NoStorageAccess(platform_error(
        "User canceled the operation"
    ))));
    assert!(denied(E::NoStorageAccess(platform_error(
        "prompt dismissed"
    ))));
    assert!(denied(E::PlatformFailure(platform_error(
        "Access is denied"
    ))));
    assert!(backend(E::PlatformFailure(platform_error("disk on fire"))));
    assert!(backend(E::TooLong("account".into(), 64)));
    assert!(backend(E::Invalid("service".into(), "empty".into())));
}

/// The stores' typed errors decide before any words do (a locale changes the
/// words): the real `OSStatus` and Secret Service values.
#[cfg(target_os = "macos")]
#[test]
fn macos_statuses_are_classified_by_code() {
    use keyring_core::Error as E;
    let status = |code: i32| -> Box<dyn std::error::Error + Send + Sync> {
        Box::new(security_framework::base::Error::from_code(code))
    };
    // Locked keychain with no way to prompt (an SSH or launchd session).
    assert!(matches!(
        classify(E::PlatformFailure(status(-25308))),
        CredentialError::Unavailable(_)
    ));
    // The user cancelled, or authorization failed, or `set` met the duplicate
    // its refused read left behind.
    for code in [-128, -25293, -25299] {
        assert!(
            matches!(
                classify(E::PlatformFailure(status(code))),
                CredentialError::Denied(_)
            ),
            "{code}"
        );
    }
    // Any other status is the backend's.
    assert!(matches!(
        classify(E::PlatformFailure(status(-50))),
        CredentialError::Backend(_)
    ));
}

#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
))]
#[test]
fn secret_service_errors_are_classified_by_type() {
    use keyring_core::Error as E;
    use secret_service::Error as S;
    let boxed = |error: S| -> Box<dyn std::error::Error + Send + Sync> { Box::new(error) };

    // The platform module decides by type, before any words are read.
    assert!(matches!(
        platform::refine(boxed(S::Prompt).as_ref(), "x"),
        Some(CredentialError::Denied(_))
    ));
    for error in [
        S::Locked,
        S::NoResult,
        S::Unavailable,
        S::PromptDisconnected,
    ] {
        assert!(matches!(
            platform::refine(boxed(error).as_ref(), "x"),
            Some(CredentialError::Unavailable(_))
        ));
    }
    assert!(platform::refine(boxed(S::Crypto("x")).as_ref(), "x").is_none());

    // And end to end, wrapped as the real store wraps them: a dismissed prompt
    // arrives as `NoStorageAccess`, a vanished service as `PlatformFailure`.
    assert!(matches!(
        classify(E::NoStorageAccess(boxed(S::Prompt))),
        CredentialError::Denied(_)
    ));
    for error in [S::Unavailable, S::PromptDisconnected] {
        assert!(matches!(
            classify(E::PlatformFailure(boxed(error))),
            CredentialError::Unavailable(_)
        ));
    }
}

#[cfg(target_os = "windows")]
#[test]
fn windows_codes_are_classified() {
    use keyring_core::Error as E;
    for (text, denied) in [
        ("Windows error code 5", true),
        ("Windows error code 1223", true),
        ("Windows error code 87", false),
    ] {
        let error = classify(E::PlatformFailure(platform_error(text)));
        assert_eq!(
            matches!(error, CredentialError::Denied(_)),
            denied,
            "{text}"
        );
    }
}

/// This build compiles a native store in for every platform lulu supports, so
/// a release build can never end up with no keyring by accident (the
/// `keyring` crate's mock stores "work" and persist nothing). A platform with
/// none is `Unavailable`, which is what the contract says.
#[test]
fn the_platform_has_a_native_store_compiled_in() {
    #[cfg(target_os = "macos")]
    assert_eq!(
        KeyringStore::platform_backend(),
        Some("apple-native-keyring-store")
    );
    #[cfg(target_os = "windows")]
    assert_eq!(
        KeyringStore::platform_backend(),
        Some("windows-native-keyring-store")
    );
    #[cfg(any(
        target_os = "linux",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    assert_eq!(
        KeyringStore::platform_backend(),
        Some("zbus-secret-service-keyring-store")
    );
    #[cfg(not(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    )))]
    {
        assert_eq!(KeyringStore::platform_backend(), None);
        assert!(!KeyringStore::new(test_service("unsupported")).is_available());
    }
}

/// On macOS and Windows opening the store does no I/O, so the guard can check
/// what `open` really builds, not just what the constant says.
#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn opening_builds_the_native_store_not_a_mock() {
    let store = platform::open().expect("the native store opens without I/O");
    let vendor = store.vendor();
    assert!(!vendor.to_ascii_lowercase().contains("mock"), "{vendor}");
    let expected = KeyringStore::platform_backend().expect("a native store");
    assert!(vendor.contains(expected), "{vendor} is not {expected}");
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

/// Deletes the accounts a real-keyring test may have created, even when an
/// assertion failed halfway.
struct Cleanup<'a>(&'a KeyringStore, &'a [&'a str]);

impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        for account in self.1 {
            let _ = self.0.delete(account);
        }
    }
}

#[test]
#[ignore = "needs a logged-in desktop session and the OS keyring"]
fn the_os_keyring_keeps_the_contract() {
    let store = KeyringStore::new(test_service("contract"));
    let _cleanup = Cleanup(&store, &["provider:one", "provider:two"]);
    contract(&store, ["provider:one", "provider:two"]);
}

#[test]
#[ignore = "needs a logged-in desktop session and the OS keyring"]
fn the_os_keyring_is_the_native_store_not_a_mock() {
    let store = KeyringStore::new(test_service("backend"));
    assert!(store.is_available());
    let vendor = store.backend_name().expect("a native store");
    let expected = KeyringStore::platform_backend().expect("a native store is compiled in");
    assert!(vendor.contains(expected), "{vendor} is not {expected}");
    assert!(!vendor.to_ascii_lowercase().contains("mock"), "{vendor}");
}

#[test]
#[ignore = "needs a logged-in desktop session and the OS keyring"]
fn two_os_services_do_not_see_each_others_entries() {
    let a = KeyringStore::new(test_service("a"));
    let b = KeyringStore::new(test_service("b"));
    let _cleanup = (
        Cleanup(&a, &["provider:shared"]),
        Cleanup(&b, &["provider:shared"]),
    );
    a.set("provider:shared", &secret("only-in-a")).unwrap();
    assert_eq!(exposed(b.get("provider:shared").unwrap()), None);
    assert_eq!(
        exposed(a.get("provider:shared").unwrap()),
        Some("only-in-a".to_string())
    );
    b.set("provider:shared", &secret("only-in-b")).unwrap();
    assert_eq!(
        exposed(a.get("provider:shared").unwrap()),
        Some("only-in-a".to_string())
    );
}

/// Every home has a service of its own, named after its canonical path, the
/// default home (`~/.lulu`) included; a symlink and its target are one home.
#[test]
fn every_home_has_its_own_keyring_service() {
    use std::path::Path;
    assert_ne!(
        service_for_home(Path::new("/home/me/.lulu")),
        DEFAULT_SERVICE,
        "no home, the default one included, has the bare prefix"
    );

    let root = tempfile::tempdir().expect("a temp dir");
    // The default home is a home like any other: `<home>/.lulu`.
    let default_home = root.path().join("me").join(".lulu");
    std::fs::create_dir_all(&default_home).expect("the default home");
    let canonical_default = std::fs::canonicalize(&default_home).expect("it exists");
    assert_eq!(
        service_for_home(&default_home),
        format!("{DEFAULT_SERVICE}:{}", canonical_default.display())
    );

    let real = root.path().join("real-home");
    std::fs::create_dir(&real).expect("a home");
    let canonical = std::fs::canonicalize(&real).expect("it exists");
    let expected = format!("{DEFAULT_SERVICE}:{}", canonical.display());
    assert_eq!(service_for_home(&real), expected);
    #[cfg(unix)]
    {
        let link = root.path().join("link-to-home");
        std::os::unix::fs::symlink(&real, &link).expect("a symlink");
        assert_eq!(service_for_home(&link), expected, "one home, one service");
    }
    assert_ne!(service_for_home(&real), service_for_home(root.path()));
    assert_ne!(service_for_home(&real), service_for_home(&default_home));
}

/// A home that is not there yet gets the service it has once it exists, also
/// under a symlinked parent: the first start chooses the service before the
/// folder is made, and the next start must find the same one.
#[test]
fn a_home_not_created_yet_has_the_service_it_will_have() {
    let root = tempfile::tempdir().expect("a temp dir");
    let real_parent = root.path().join("real-parent");
    std::fs::create_dir(&real_parent).expect("a parent");
    let canonical_parent = std::fs::canonicalize(&real_parent).expect("it exists");
    let expected = format!(
        "{DEFAULT_SERVICE}:{}",
        canonical_parent.join("a").join(".lulu").display()
    );

    // Not there yet, spelled through a symlinked parent (unix) or directly.
    #[cfg(unix)]
    let spelled_parent = {
        let link = root.path().join("link-to-parent");
        std::os::unix::fs::symlink(&real_parent, &link).expect("a symlink");
        link
    };
    #[cfg(not(unix))]
    let spelled_parent = real_parent.clone();
    let home = spelled_parent.join("a").join(".lulu");
    assert!(!home.exists());
    let before = service_for_home(&home);
    assert_eq!(before, expected);

    std::fs::create_dir_all(&home).expect("the home is created");
    assert_eq!(service_for_home(&home), before, "created: the same service");
    assert_eq!(
        service_for_home(&canonical_parent.join("a").join(".lulu")),
        before
    );
}

/// The store says which service it keeps its entries in; an in-memory store has none.
#[test]
fn a_keyring_store_names_its_service() {
    let store = KeyringStore::new("lulu-coding-agent:/tmp/x");
    assert_eq!(store.keyring_service(), Some("lulu-coding-agent:/tmp/x"));
    assert_eq!(MemoryStore::new().keyring_service(), None);
}

/// Two different homes never share a service: a path that is not UTF-8 keeps its
/// exact bytes in the name, so two of them (or one beside a literal U+FFFD)
/// differ.
#[cfg(unix)]
#[test]
fn homes_whose_names_are_not_utf8_get_services_of_their_own() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;
    // Under a folder that exists (its canonical spelling is the prefix), whose
    // own name is valid UTF-8.
    let root = tempfile::tempdir().expect("a temp dir");
    let base = std::fs::canonicalize(root.path()).expect("it exists");
    let a = base.join(OsStr::from_bytes(b"lulu-\xff-a"));
    let b = base.join(OsStr::from_bytes(b"lulu-\xfe-a"));
    let literal = base.join("lulu-\u{fffd}-a");
    let services = [&a, &b, &literal].map(|path| service_for_home(path));
    assert_ne!(services[0], services[1]);
    assert_ne!(services[0], services[2]);
    assert_ne!(services[1], services[2]);
    let prefix = format!("lulu-coding-agent:{}/lulu-", base.display());
    assert!(services[0].starts_with(&prefix));
    // A folder that really holds U+FFFD is told apart from the lossy text of the others.
    assert!(services[2].starts_with(&format!("{prefix}\u{fffd}-a#")));
}

/// A store lists the accounts it keeps, never a secret, and only its own
/// service's: the in-memory one always can, an unavailable one says so.
#[test]
fn the_memory_store_lists_its_accounts() {
    let store = MemoryStore::new();
    assert_eq!(store.accounts(), Ok(Some(Vec::new())));
    store.set("provider:b", &secret("kb")).unwrap();
    store.set("provider:a", &secret("ka")).unwrap();
    assert_eq!(
        store.accounts(),
        Ok(Some(vec![
            "provider:a".to_string(),
            "provider:b".to_string()
        ]))
    );
    store.delete("provider:a").unwrap();
    assert_eq!(store.accounts(), Ok(Some(vec!["provider:b".to_string()])));
    assert!(matches!(
        MemoryStore::unavailable().accounts(),
        Err(CredentialError::Unavailable(_))
    ));
}

/// The keyring store lists what its service holds through the platform's
/// search, leaves another service's entries out, answers `None` when the
/// platform cannot search (the caller works from names it knows), and reports
/// a failed search instead of an empty list.
#[test]
fn the_keyring_store_lists_its_services_accounts_when_the_platform_can() {
    let (store, shared, _) = fake_keyring(0);
    assert_eq!(store.accounts(), Ok(Some(Vec::new())));
    store.set("provider:b", &secret("kb")).unwrap();
    store.set("provider:a", &secret("ka")).unwrap();
    shared.secrets.lock().unwrap().insert(
        (
            "lulu-coding-agent:/another-home".to_string(),
            "provider:other".to_string(),
        ),
        b"x".to_vec(),
    );
    assert_eq!(
        store.accounts(),
        Ok(Some(vec![
            "provider:a".to_string(),
            "provider:b".to_string()
        ]))
    );

    shared.fail_next(|| keyring_core::Error::PlatformFailure("search failed".into()));
    assert!(matches!(
        store.accounts(),
        Err(CredentialError::Backend(_) | CredentialError::Unavailable(_))
    ));
    assert_eq!(
        store.accounts().map(|found| found.map(|v| v.len())),
        Ok(Some(2))
    );

    // A foreign entry whose service merely extends this one (`<service>/x`).
    shared.secrets.lock().unwrap().insert(
        (
            "lulu-coding-agent-fake/x".to_string(),
            "provider:extends".to_string(),
        ),
        b"x".to_vec(),
    );
    // A store that ignores the spec still lists only this service's accounts.
    shared.sloppy_search.store(true, Ordering::SeqCst);
    assert_eq!(
        store.accounts(),
        Ok(Some(vec![
            "provider:a".to_string(),
            "provider:b".to_string()
        ]))
    );

    shared.no_search.store(true, Ordering::SeqCst);
    assert_eq!(store.accounts(), Ok(None), "no search: cannot list");
    // A store with no listing at all is the trait's default.
    struct Bare;
    impl CredentialStore for Bare {
        fn get(&self, _: &str) -> Result<Option<SecretString>, CredentialError> {
            Ok(None)
        }
        fn set(&self, _: &str, _: &SecretString) -> Result<(), CredentialError> {
            Ok(())
        }
        fn delete(&self, _: &str) -> Result<(), CredentialError> {
            Ok(())
        }
        fn is_available(&self) -> bool {
            true
        }
    }
    assert_eq!(Bare.accounts(), Ok(None));
}

fn address(base_url: Option<&str>, protocol: &str) -> KeyAddress {
    KeyAddress {
        base_url: base_url.map(str::to_string),
        protocol: protocol.to_string(),
    }
}

#[test]
fn a_bound_key_round_trips_with_its_address() {
    for (base_url, key) in [
        (None, "sk-plain"),
        (Some("https://api.groq.com/openai/v1"), "sk-groq"),
        (Some("http://localhost:1234"), ""),
        // The key is whatever follows the header: line breaks, colons, the
        // header itself.
        (None, "multi\nline\r\nlulu-key/1\n=x"),
    ] {
        let bound = BoundKey::new(secret(key), address(base_url, "openai"));
        let stored = bound.encode().unwrap();
        let back = BoundKey::decode(&stored).unwrap();
        assert_eq!(back.key().expose_secret(), key);
        assert_eq!(back.address(), &address(base_url, "openai"));
    }
}

#[test]
fn a_bound_key_goes_through_the_stores_string_api() {
    let store = MemoryStore::new();
    let account = provider_account("Groq");
    let bound = BoundKey::new(secret("sk-groq"), address(Some("https://x.test"), "openai"));
    store.set(&account, &bound.encode().unwrap()).unwrap();
    let read = BoundKey::decode(&store.get(&account).unwrap().unwrap()).unwrap();
    assert_eq!(read.key().expose_secret(), "sk-groq");
    assert_eq!(read.address().base_url.as_deref(), Some("https://x.test"));
}

#[test]
fn a_value_that_is_not_a_bound_key_is_refused_and_never_echoed() {
    for stored in [
        "sk-a-bare-key-from-before",
        "",
        "lulu-key/1",
        "lulu-key/1\nopenai",
        "lulu-key/1\nopenai\n-",
        "lulu-key/1\nopenai\nhttps://no-marker.test\nkey",
        "lulu-key/1\nopenai\n=\nkey",
        "lulu-key/1\n\n-\nkey",
        "lulu-key/1\r\nopenai\n-\nkey",
        "{\"key\":\"sk-json\"}",
    ] {
        let error = BoundKey::decode(&secret(stored)).unwrap_err();
        assert_eq!(error, BindError::Unrecognised, "{stored:?}");
        assert!(!error.to_string().contains("sk-"), "{error}");
    }
}

#[test]
fn a_newer_version_is_told_apart_and_not_read() {
    let error = BoundKey::decode(&secret("lulu-key/2\nopenai\n-\nsk-future")).unwrap_err();
    assert_eq!(error, BindError::NewerVersion);
    assert!(!error.to_string().contains("sk-future"));
    // Only a number above this one is a later version: the rest is damage.
    for header in [
        "lulu-key/0",
        "lulu-key/",
        "lulu-key/x",
        "lulu-key/99999999999999",
    ] {
        let stored = secret(&format!("{header}\nopenai\n-\nsk"));
        assert_eq!(
            BoundKey::decode(&stored).unwrap_err(),
            BindError::Unrecognised,
            "{header}"
        );
    }
}

#[test]
fn an_address_with_a_line_break_is_not_recorded() {
    for bad in [
        address(Some("http://a\nb"), "openai"),
        address(Some("http://a\rb"), "openai"),
        address(Some(""), "openai"),
        address(None, ""),
        address(None, "open\nai"),
    ] {
        let bound = BoundKey::new(secret("sk-x"), bad.clone());
        assert_eq!(
            bound.encode().unwrap_err(),
            BindError::BadAddress,
            "{bad:?}"
        );
    }
}

#[test]
fn a_bound_key_never_shows_in_debug() {
    let bound = BoundKey::new(secret("sk-never-shown"), address(None, "openai"));
    let shown = format!("{bound:?}");
    assert!(!shown.contains("sk-never-shown"), "{shown}");
    assert!(shown.contains("openai"));
}

/// An error says what happened, and where the keyring is left alone by the
/// person's choice it does not begin "no OS keyring is available", which
/// would contradict the choice.
#[test]
fn an_error_by_choice_reads_alone() {
    let off = CredentialError::Off("the OS keyring is off (key_store: env)".to_string());
    assert_eq!(off.to_string(), "the OS keyring is off (key_store: env)");
    assert_eq!(off.reason(), "the OS keyring is off (key_store: env)");
    let missing = CredentialError::Unavailable("no Secret Service".to_string());
    assert_eq!(
        missing.to_string(),
        "no OS keyring is available: no Secret Service"
    );
    for error in [&off, &missing] {
        assert!(error.is_unavailable());
    }
    assert!(!CredentialError::Denied("no".to_string()).is_unavailable());
    assert!(!CredentialError::Backend("x".to_string()).is_unavailable());
}
