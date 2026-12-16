//! `lulu keys set`: a piped value kept and never printed, and what keeps nothing.

use std::io::Cursor;

use agent::credentials::MemoryStore;

use super::*;

const ACCOUNT: &str = "mcp:lulu-tavily/lulu-tavily:TAVILY_API_KEY";
const VALUE: &str = "tvly-canary-0123456789";

fn kept(store: &MemoryStore) -> Option<String> {
    store
        .get(ACCOUNT)
        .unwrap()
        .map(|value| value.expose_secret().to_owned())
}

#[test]
fn a_piped_value_is_kept_under_the_account_and_never_printed() {
    let store = MemoryStore::new();
    let value = read_line(&mut Cursor::new(format!("  {VALUE}\nrest\n"))).unwrap();
    let mut out = Vec::new();
    assert_eq!(keep(ACCOUNT, &store, &value, &mut out), 0);
    assert_eq!(kept(&store).as_deref(), Some(VALUE));
    let said = String::from_utf8(out).unwrap();
    assert!(said.contains(ACCOUNT), "{said}");
    assert!(!said.contains(VALUE), "{said}");
}

#[test]
fn an_empty_value_or_a_store_that_refuses_keeps_nothing() {
    let store = MemoryStore::new();
    let empty = read_line(&mut Cursor::new("\n")).unwrap();
    assert_eq!(keep(ACCOUNT, &store, &empty, &mut Vec::new()), 1);
    assert_eq!(kept(&store), None);

    let mut out = Vec::new();
    let value = SecretString::from(VALUE.to_owned());
    assert_eq!(
        keep(ACCOUNT, &MemoryStore::unavailable(), &value, &mut out),
        1
    );
    let said = String::from_utf8(out).unwrap();
    assert!(said.contains("Nothing was kept"), "{said}");
    assert!(!said.contains(VALUE), "{said}");
}

/// Where the keyring is off a server's secret has nowhere to go, and the
/// command says so before it asks for the secret.
#[test]
fn nothing_is_asked_where_nothing_can_be_kept() {
    use agent::config::{KeyStore, SavedKeyStore};

    let service = || "lulu-coding-agent:/x".to_string();
    let none = SecretEnv::default();
    let keyring = KeySource::choose(None, KeyStore::Keyring, service());
    assert_eq!(refusal(&keyring, ACCOUNT, &none), None);

    // Under env there is nowhere to keep it, and the words name the
    // variable the secret is read from instead.
    let env = KeySource::choose(None, KeyStore::Env, service());
    let words = refusal(&env, ACCOUNT, &none).expect("a refusal under env");
    assert_eq!(
        words,
        "the OS keyring is off (key_store: env): a server's secret is read from lulu's own \
         environment, so nothing was kept; a plugin's key is not read from lulu's \
         environment until you allow it: choose Use $TAVILY_API_KEY on the key in /plugins, \
         or map it under secret_env in your config, then export TAVILY_API_KEY before you \
         start lulu."
    );
    // A server the user configured reads the variable of its own name.
    let words = refusal(&env, "mcp:mine:TAVILY_API_KEY", &none).expect("a refusal under env");
    assert!(
        words.contains("export TAVILY_API_KEY before you start lulu (it is read when"),
        "{words}"
    );
    let renamed = SecretEnv::from_value(&serde_json::json!({
        "lulu-tavily/lulu-tavily": {"TAVILY_API_KEY": "WORK_TAVILY"}
    }));
    let words = refusal(&env, ACCOUNT, &renamed).expect("a refusal under env");
    assert!(
        words.contains("export WORK_TAVILY before you start lulu"),
        "{words}"
    );
    let bad = SecretEnv::from_value(&serde_json::json!({
        "lulu-tavily/lulu-tavily": {"TAVILY_API_KEY": "PATH"}
    }));
    let words = refusal(&env, ACCOUNT, &bad).expect("a refusal under env");
    assert!(words.contains("secret_env maps TAVILY_API_KEY"), "{words}");
    for text in [&words, &refusal(&env, ACCOUNT, &none).unwrap()] {
        assert!(!text.contains("key_store: keyring"), "{text}");
    }

    let memory = KeySource::choose(Some("memory"), KeyStore::Keyring, service());
    assert!(refusal(&memory, ACCOUNT, &none)
        .expect("a refusal in memory mode")
        .contains("LULU_KEYRING=memory"));
    let pretend = KeySource::choose(Some("unavailable"), KeyStore::Keyring, service());
    let said = refusal(&pretend, ACCOUNT, &none).expect("a refusal with no keyring");
    assert!(said.contains("LULU_KEYRING=unavailable"), "{said}");
    assert!(said.contains("key_store: keyring"), "{said}");

    // An unreadable config fails closed to the environment: refused too.
    let unreadable = SavedKeyStore {
        store: KeyStore::Env,
        problem: Some(agent::config::SavedKeyStoreProblem::Unreadable),
    };
    let source = KeySource::choose_saved(None, &unreadable, service());
    assert!(refusal(&source, ACCOUNT, &none).is_some());
}

#[test]
fn only_a_server_secrets_account_is_taken() {
    assert!(check_account(ACCOUNT).is_ok());
    assert!(check_account("mcp:github:GITHUB_TOKEN").is_ok());
    let provider = check_account("provider:Groq").unwrap_err().to_string();
    assert!(provider.contains("Model settings"), "{provider}");
    for bad in ["Groq", "mcp:tavily", "mcp:tavily:lower-case"] {
        assert!(check_account(bad).is_err(), "{bad}");
    }
}
