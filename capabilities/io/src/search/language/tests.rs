//! Languages from extensions and names, the advertised names, and the unknown one's message.

use super::*;
use std::path::Path;

#[test]
fn detects_common_languages_from_extension() {
    assert_eq!(detect_from_path(Path::new("a.rs")), Some(Language::Rust));
    assert_eq!(detect_from_path(Path::new("a.py")), Some(Language::Python));
    assert_eq!(
        detect_from_path(Path::new("a.ts")),
        Some(Language::TypeScript)
    );
    assert_eq!(detect_from_path(Path::new("a.tsx")), Some(Language::Tsx));
    assert_eq!(detect_from_path(Path::new("a.go")), Some(Language::Go));
    assert_eq!(detect_from_path(Path::new("a.unknown")), None);
    assert_eq!(detect_from_path(Path::new("no-extension")), None);
}

#[test]
fn parses_common_language_names_and_aliases() {
    assert_eq!(parse_language("rust"), Some(Language::Rust));
    assert_eq!(parse_language("RS"), Some(Language::Rust));
    assert_eq!(parse_language("py"), Some(Language::Python));
    assert_eq!(parse_language("c++"), Some(Language::Cpp));
    assert_eq!(parse_language("nonsense"), None);
}

/// The names the schemas advertise (`capabilities_core::CODE_LANGUAGES`)
/// are the table's canonical names, in the same order: a language added to
/// one and not the other fails here, in either direction.
#[test]
fn the_advertised_language_names_are_the_tables_canonical_names() {
    let table: Vec<&str> = canonical_names().collect();
    assert_eq!(
        table,
        capabilities_core::CODE_LANGUAGES,
        "capabilities_core::CODE_LANGUAGES and the LANGUAGES table must list the same \
         names in the same order"
    );
}

/// Every advertised name is accepted as written, and is its own canonical
/// spelling, so a model that copies one from the schema is never refused.
#[test]
fn every_advertised_name_parses_to_itself() {
    for name in capabilities_core::CODE_LANGUAGES {
        let lang = parse_language(name).unwrap_or_else(|| panic!("`{name}` does not parse"));
        assert_eq!(short_name(lang), *name);
    }
}

#[test]
fn the_unknown_language_message_lists_the_names_within_the_error_limit() {
    let message = unknown_language_message("klingon");
    assert!(
        message.starts_with("unknown language `klingon`."),
        "{message}"
    );
    for name in capabilities_core::CODE_LANGUAGES {
        assert!(message.contains(name), "`{name}` missing: {message}");
    }
    assert!(
        !message.contains("rs,"),
        "aliases are not listed: {message}"
    );
    // A long wrong value cannot push the names out of the limit.
    let long = unknown_language_message(&"x".repeat(5_000));
    assert!(
        long.len() <= capabilities_core::MAX_ERROR_BYTES,
        "{}",
        long.len()
    );
    assert!(long.contains("hcl"), "{long}");
    let multibyte = unknown_language_message(&"é".repeat(5_000));
    assert!(
        multibyte.len() <= capabilities_core::MAX_ERROR_BYTES,
        "{}",
        multibyte.len()
    );
    assert!(multibyte.contains("hcl"), "{multibyte}");
}
