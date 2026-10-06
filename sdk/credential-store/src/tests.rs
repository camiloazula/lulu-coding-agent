use super::*;

fn secret(value: &str) -> SecretString {
    SecretString::from(value.to_string())
}

fn exposed(found: Option<SecretString>) -> Option<String> {
    found.map(|secret| secret.expose_secret().to_string())
}

/// The contract every store keeps, written once against the trait: the
/// in-memory store runs it always, the OS keyring (`#[ignore]`d) on a machine
/// with one. `accounts` are the entries it may create; it leaves none behind.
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

    // A secret is kept exactly: empty, long, and with awkward characters.
    for value in [
        "",
        "sk-live \u{1f511} \"quoted\" \n tail",
        &"k".repeat(2000),
    ] {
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

fn platform_error(text: &str) -> Box<dyn std::error::Error + Send + Sync> {
    text.into()
}

/// The backend's errors map as the ticket says: no store or a locked one is
/// `Unavailable`, a refusal `Denied`, the rest `Backend`.
#[test]
fn backend_errors_are_classified() {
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
        "No Secret Service running"
    ))));
    assert!(denied(E::NoStorageAccess(platform_error(
        "User canceled the operation"
    ))));
    assert!(denied(E::PlatformFailure(platform_error(
        "Access is denied"
    ))));
    assert!(backend(E::PlatformFailure(platform_error("disk on fire"))));
    assert!(backend(E::BadEncoding(vec![0xff])));
    assert!(backend(E::TooLong("account".into(), 64)));
    assert!(backend(E::Invalid("service".into(), "empty".into())));
    // Whatever the text says, a classified error never contains the secret
    // bytes the backend handed back with `BadEncoding`.
    assert!(!classify(E::BadEncoding(b"sk-secret".to_vec()))
        .to_string()
        .contains("sk-secret"));
}

/// This build compiles a native store in for every platform lulu supports, so
/// a release build can never end up with no keyring by accident (the
/// `keyring` crate's mock stores "work" and persist nothing). A platform with
/// none would be `Unavailable`, which is what the contract says.
#[test]
fn the_platform_has_a_native_store_compiled_in() {
    #[cfg(any(
        target_os = "macos",
        target_os = "windows",
        all(
            unix,
            not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        )
    ))]
    {
        let name = KeyringStore::platform_backend().expect("a native store for this platform");
        #[cfg(target_os = "macos")]
        assert_eq!(name, "apple-native-keyring-store");
        #[cfg(target_os = "windows")]
        assert_eq!(name, "windows-native-keyring-store");
        #[cfg(all(
            unix,
            not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        ))]
        assert_eq!(name, "zbus-secret-service-keyring-store");
    }
    #[cfg(not(any(
        target_os = "macos",
        target_os = "windows",
        all(
            unix,
            not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        )
    )))]
    {
        assert_eq!(KeyringStore::platform_backend(), None);
        assert!(!KeyringStore::default().is_available());
    }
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

#[test]
#[ignore = "needs a logged-in desktop session and the OS keyring"]
fn the_os_keyring_keeps_the_contract() {
    let store = KeyringStore::new(test_service("contract"));
    contract(&store, ["provider:one", "provider:two"]);
}

#[test]
#[ignore = "needs a logged-in desktop session and the OS keyring"]
fn the_os_keyring_is_the_native_store_not_a_mock() {
    let store = KeyringStore::new(test_service("backend"));
    assert!(store.is_available());
    let vendor = store.backend_name().expect("a native store");
    let expected = KeyringStore::platform_backend().expect("a native store is compiled in");
    assert!(
        vendor.contains(expected) || expected.contains(vendor.as_str()),
        "{vendor} is not {expected}"
    );
    assert!(!vendor.to_ascii_lowercase().contains("mock"), "{vendor}");
}

#[test]
#[ignore = "needs a logged-in desktop session and the OS keyring"]
fn two_os_services_do_not_see_each_others_entries() {
    let a = KeyringStore::new(test_service("a"));
    let b = KeyringStore::new(test_service("b"));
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
    a.delete("provider:shared").unwrap();
    b.delete("provider:shared").unwrap();
}
