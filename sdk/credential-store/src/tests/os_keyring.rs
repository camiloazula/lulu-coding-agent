//! The OS keyring itself: the contract, a service a Lulu home, and listing accounts.

use super::*;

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
    let first = KeyringStore::new(test_service("a"));
    let second = KeyringStore::new(test_service("b"));
    let _cleanup = (
        Cleanup(&first, &["provider:shared"]),
        Cleanup(&second, &["provider:shared"]),
    );
    first.set("provider:shared", &secret("only-in-a")).unwrap();
    assert_eq!(exposed(second.get("provider:shared").unwrap()), None);
    assert_eq!(
        exposed(first.get("provider:shared").unwrap()),
        Some("only-in-a".to_string())
    );
    second.set("provider:shared", &secret("only-in-b")).unwrap();
    assert_eq!(
        exposed(first.get("provider:shared").unwrap()),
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
    let spelled_parent = real_parent;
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
    let first = base.join(OsStr::from_bytes(b"lulu-\xff-a"));
    let second = base.join(OsStr::from_bytes(b"lulu-\xfe-a"));
    let literal = base.join("lulu-\u{fffd}-a");
    let services = [&first, &second, &literal].map(|path| service_for_home(path));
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
        store.accounts().map(|found| found.map(|value| value.len())),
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
