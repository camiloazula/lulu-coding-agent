//! A secret from the store: its declaration's rules, the notes, and the stanza's schema.

use std::path::Path;

use super::{SecretDeclaration, SecretFromStore};
use crate::EnvSource;
use tool_types::{check_golden, render_golden};

fn secret(env: &str, label: &str, url: Option<&str>) -> SecretFromStore {
    SecretFromStore {
        env: env.to_owned(),
        label: label.to_owned(),
        url: url.map(str::to_owned),
        optional: false,
    }
}

#[test]
fn a_good_declaration_passes() {
    assert_eq!(
        secret(
            "TAVILY_API_KEY",
            "Tavily API key",
            Some("https://app.tavily.com")
        )
        .check(),
        Ok(())
    );
    assert_eq!(secret("_TOKEN2", "Token", None).check(), Ok(()));
}

#[test]
fn each_rule_refuses_what_it_names() {
    let long = "x".repeat(61);
    for (bad, says) in [
        (secret("tavily_key", "Key", None), "capital letters"),
        (secret("2KEY", "Key", None), "capital letters"),
        (secret("A-B", "Key", None), "capital letters"),
        (secret("", "Key", None), "capital letters"),
        (secret("PLUGIN_DATA", "Key", None), "lulu sets it"),
        (secret("PLUGIN_ROOT", "Key", None), "lulu sets it"),
        (secret("PATH", "Key", None), "needs to run"),
        (secret("KEY", " ", None), "empty"),
        (secret("KEY", &long, None), "60 characters"),
        (secret("KEY", "two\nlines", None), "one line"),
        (secret("KEY", "Key", Some("http://app.tavily.com")), "https"),
        (
            secret("KEY", "Key", Some("app.tavily.com")),
            "not an address",
        ),
        (
            secret("KEY", "Key", Some("https://me:pw@app.tavily.com")),
            "password",
        ),
    ] {
        let error = bad.check().unwrap_err().to_string();
        assert!(error.contains(says), "{bad:?}: {error}");
    }
}

#[test]
fn the_note_says_the_state_and_never_a_value() {
    let required = secret("KEY", "Tavily API key", None);
    assert_eq!(required.note(true), "key set: Tavily API key");
    assert_eq!(required.note(false), "key missing: Tavily API key");
    let optional = SecretFromStore {
        optional: true,
        ..required
    };
    assert_eq!(optional.note(false), "no key (optional): Tavily API key");
    assert_eq!(optional.note(true), "key set: Tavily API key");
    assert_eq!(
        optional.account("lulu-tavily/lulu-tavily"),
        "mcp:lulu-tavily/lulu-tavily:KEY"
    );
}

#[test]
fn the_env_note_says_where_the_key_comes_from_and_never_a_value() {
    let required = secret("KEY", "Brave key", None);
    let ok = EnvSource::Variable("WORK_KEY".to_owned());
    assert_eq!(
        required.env_note(&ok, true),
        "key set: Brave key (from $WORK_KEY)"
    );
    assert_eq!(
        required.env_note(&ok, false),
        "key missing: Brave key (export $WORK_KEY before starting lulu)"
    );
    let optional = SecretFromStore {
        optional: true,
        ..required.clone()
    };
    assert_eq!(
        optional.env_note(&ok, false),
        "no key (optional): Brave key (from $WORK_KEY)"
    );
    let bad = EnvSource::Unusable("secret_env maps KEY to \"PATH\"".to_owned());
    let waiting = EnvSource::NotAllowed("KEY".to_owned());
    assert_eq!(
        required.env_note(&waiting, false),
        "key missing: Brave key (not read until you allow it: use $KEY)"
    );
    assert_eq!(
        optional.env_note(&waiting, false),
        "no key (optional): Brave key (not read until you allow it: use $KEY)"
    );
    assert_eq!(
        required.env_note(&bad, true),
        "key missing: Brave key (secret_env maps KEY to \"PATH\")"
    );
}

#[test]
fn the_stanza_reads_with_optional_defaulting_to_false_and_refuses_unknown_fields() {
    let read: Vec<SecretDeclaration> = serde_json::from_str(
        r#"[{"server": "tavily", "env": "TAVILY_API_KEY", "label": "Tavily API key", "url": "https://app.tavily.com"},
                {"server": "tavily", "env": "OTHER", "label": "Other", "optional": true}]"#,
    )
    .unwrap();
    assert!(!read[0].optional);
    assert!(read[1].optional);
    assert_eq!(read[1].secret().env, "OTHER");
    assert!(serde_json::from_str::<Vec<SecretDeclaration>>(
        r#"[{"server": "s", "env": "K", "label": "L", "value": "sk-1"}]"#
    )
    .is_err());
}

/// The `secrets` stanza of `hooks.json`, as a plugin author validates it.
#[test]
fn the_golden_schema_of_the_secrets_stanza_matches_the_type() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../capabilities-core/golden/hooks_json/secrets.json");
    /// The `secrets` stanza: a list of secrets the plugin's servers are owed.
    #[derive(schemars::JsonSchema)]
    #[schemars(rename = "secrets")]
    #[expect(dead_code, reason = "only its schema is read")]
    struct Secrets(Vec<SecretDeclaration>);
    let schema = serde_json::to_value(schemars::schema_for!(Secrets)).unwrap();
    check_golden(&path, &render_golden(schema)).unwrap();
}
