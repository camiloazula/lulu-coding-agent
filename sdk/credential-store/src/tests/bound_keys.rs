//! A key bound to its address: its round trip, refusals, versions and debug form.

use super::*;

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
