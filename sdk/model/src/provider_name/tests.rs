//! Provider names: valid and refused ones, exact comparison, legacy names, serde, maps.

use super::*;

#[test]
fn valid_names_are_accepted_as_written() {
    for name in [
        "anthropic",
        "Local Ollama",
        "Work OpenAI",
        "groq-1",
        "a.b_c",
        "x",
        &"n".repeat(64),
    ] {
        let parsed = ProviderName::new(name).unwrap();
        assert_eq!(parsed.as_str(), name);
        assert_eq!(parsed.to_string(), name);
    }
}

#[test]
fn invalid_names_are_refused_with_the_reason() {
    for (name, fragment) in [
        ("", "empty"),
        (" lead", "start or end"),
        ("trail ", "start or end"),
        ("a:b", "`:`"),
        ("tab\tname", "may only use"),
        ("new\nline", "may only use"),
        ("café", "may only use"),
        ("slash/name", "may only use"),
    ] {
        let error = ProviderName::new(name).unwrap_err();
        assert!(error.to_string().contains(fragment), "{name:?}: {error}");
        assert_eq!(error.name(), name);
    }
    let long = "n".repeat(65);
    let error = ProviderName::new(&long).unwrap_err();
    assert!(error.to_string().contains("at most 64"), "{error}");
}

#[test]
fn names_are_case_sensitive_and_compared_exactly() {
    assert_ne!(
        ProviderName::new("Groq").unwrap(),
        ProviderName::new("groq").unwrap()
    );
}

#[test]
fn only_the_two_legacy_names_stand_for_a_protocol() {
    assert_eq!(
        ProviderName::anthropic().legacy_protocol(),
        Some(BackendProtocol::Anthropic)
    );
    assert_eq!(
        ProviderName::openai().legacy_protocol(),
        Some(BackendProtocol::OpenAi)
    );
    for other in ["OpenAI", "Anthropic", "groq", "openai2", "Work openai"] {
        let name = ProviderName::new(other).unwrap();
        assert_eq!(name.legacy_protocol(), None, "{other}");
    }
}

#[test]
fn serde_is_a_plain_string_and_deserializing_validates() {
    let name = ProviderName::new("Local Ollama").unwrap();
    assert_eq!(serde_json::to_string(&name).unwrap(), "\"Local Ollama\"");
    assert_eq!(
        serde_json::from_str::<ProviderName>("\"Local Ollama\"").unwrap(),
        name
    );
    let error = serde_json::from_str::<ProviderName>("\"a:b\"").unwrap_err();
    assert!(error.to_string().contains("a:b"), "{error}");
}

#[test]
fn a_bad_key_in_a_map_is_an_error_naming_the_key() {
    let error = serde_json::from_str::<std::collections::BTreeMap<ProviderName, u8>>(
        r#"{"ok": 1, "bad:key": 2}"#,
    )
    .unwrap_err();
    assert!(error.to_string().contains("bad:key"), "{error}");
}

#[test]
fn a_name_can_look_up_a_str_keyed_map() {
    let mut map = std::collections::BTreeMap::new();
    map.insert(ProviderName::new("Groq").unwrap(), 1);
    assert_eq!(map.get("Groq"), Some(&1));
}
