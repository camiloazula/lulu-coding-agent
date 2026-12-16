//! The keyring store over a scripted backend: reopening, duplicates, and its errors.

use super::*;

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
    use keyring_core::Error as KeyringError;
    let unavailable = |error| matches!(classify(error), CredentialError::Unavailable(_));
    let denied = |error| matches!(classify(error), CredentialError::Denied(_));
    let backend = |error| matches!(classify(error), CredentialError::Backend(_));

    assert!(unavailable(KeyringError::NoDefaultStore));
    assert!(unavailable(KeyringError::NoStorageAccess(platform_error(
        "the keychain is locked"
    ))));
    assert!(unavailable(KeyringError::PlatformFailure(platform_error(
        "The name org.freedesktop.secrets was not provided by any .service files"
    ))));
    assert!(unavailable(KeyringError::PlatformFailure(platform_error(
        "User interaction is not allowed."
    ))));
    assert!(denied(KeyringError::NoStorageAccess(platform_error(
        "User canceled the operation"
    ))));
    assert!(denied(KeyringError::NoStorageAccess(platform_error(
        "prompt dismissed"
    ))));
    assert!(denied(KeyringError::PlatformFailure(platform_error(
        "Access is denied"
    ))));
    assert!(backend(KeyringError::PlatformFailure(platform_error(
        "disk on fire"
    ))));
    assert!(backend(KeyringError::TooLong("account".into(), 64)));
    assert!(backend(KeyringError::Invalid(
        "service".into(),
        "empty".into()
    )));
}

/// The stores' typed errors decide before any words do (a locale changes the
/// words): the real `OSStatus` and Secret Service values.
#[cfg(target_os = "macos")]
#[test]
fn macos_statuses_are_classified_by_code() {
    use keyring_core::Error as KeyringError;
    let status = |code: i32| -> Box<dyn std::error::Error + Send + Sync> {
        Box::new(security_framework::base::Error::from_code(code))
    };
    // Locked keychain with no way to prompt (an SSH or launchd session).
    assert!(matches!(
        classify(KeyringError::PlatformFailure(status(-25308))),
        CredentialError::Unavailable(_)
    ));
    // The user cancelled, or authorization failed, or `set` met the duplicate
    // its refused read left behind.
    for code in [-128, -25293, -25299] {
        assert!(
            matches!(
                classify(KeyringError::PlatformFailure(status(code))),
                CredentialError::Denied(_)
            ),
            "{code}"
        );
    }
    // Any other status is the backend's.
    assert!(matches!(
        classify(KeyringError::PlatformFailure(status(-50))),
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
    use keyring_core::Error as KeyringError;
    use secret_service::Error as SecretServiceError;
    let boxed =
        |error: SecretServiceError| -> Box<dyn std::error::Error + Send + Sync> { Box::new(error) };

    // The platform module decides by type, before any words are read.
    assert!(matches!(
        platform::refine(boxed(SecretServiceError::Prompt).as_ref(), "x"),
        Some(CredentialError::Denied(_))
    ));
    for error in [
        SecretServiceError::Locked,
        SecretServiceError::NoResult,
        SecretServiceError::Unavailable,
        SecretServiceError::PromptDisconnected,
    ] {
        assert!(matches!(
            platform::refine(boxed(error).as_ref(), "x"),
            Some(CredentialError::Unavailable(_))
        ));
    }
    assert!(platform::refine(boxed(SecretServiceError::Crypto("x")).as_ref(), "x").is_none());

    // And end to end, wrapped as the real store wraps them: a dismissed prompt
    // arrives as `NoStorageAccess`, a vanished service as `PlatformFailure`.
    assert!(matches!(
        classify(KeyringError::NoStorageAccess(boxed(
            SecretServiceError::Prompt
        ))),
        CredentialError::Denied(_)
    ));
    for error in [
        SecretServiceError::Unavailable,
        SecretServiceError::PromptDisconnected,
    ] {
        assert!(matches!(
            classify(KeyringError::PlatformFailure(boxed(error))),
            CredentialError::Unavailable(_)
        ));
    }
}

#[cfg(target_os = "windows")]
#[test]
fn windows_codes_are_classified() {
    use keyring_core::Error as KeyringError;
    for (text, denied) in [
        ("Windows error code 5", true),
        ("Windows error code 1223", true),
        ("Windows error code 87", false),
    ] {
        let error = classify(KeyringError::PlatformFailure(platform_error(text)));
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
