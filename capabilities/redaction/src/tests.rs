//! The redaction capability's kind, config and `after_tool` scrub.

use capabilities_core::{CapabilityContext, CapabilityKind, ToolResultHooks};

use super::*;
use crate::capability::HIDDEN_NOTE;

fn fake_anthropic_key() -> String {
    [
        "sk-ant-api03-",
        "aB3dEf6GhIjKlM9nOpQrStUvWxYz",
        "12cD3456eF7gH8",
    ]
    .concat()
}

#[test]
fn redaction_is_mandatory_not_toggleable_open_capability() {
    assert_eq!(register().kind(), CapabilityKind::Mandatory);
}

/// The only test in this crate that touches the engine's process-wide
/// options, so it needs no lock; it restores the defaults either way.
#[test]
fn configure_seeds_the_engine_options_from_config() {
    let mut cfg = config::Config::default();
    cfg.set_capability_config_str("redaction", "phone", "true");
    cfg.set_capability_config_str("redaction", "entropy", "true");
    RedactionCapability {}.configure(&cfg);
    let seeded = redaction::options();

    configure_from(&config::Config::default());
    let defaults = redaction::options();

    assert_eq!(
        seeded,
        redaction::Options {
            entropy: true,
            phone: true
        }
    );
    assert_eq!(defaults, redaction::Options::default());
}

#[test]
fn default_config_lists_both_opt_in_passes_off() {
    let defaults = RedactionCapability {}.default_config();
    assert_eq!(defaults["entropy"], "false");
    assert_eq!(defaults["phone"], "false");
}

async fn after_tool(result: &str) -> String {
    let mut result = result.to_string();
    RedactionCapability {}
        .after_tool(
            &CapabilityContext::detached(),
            "read",
            &serde_json::Value::Null,
            &mut result,
        )
        .await;
    result
}

#[tokio::test]
async fn after_tool_scrubs_the_result_in_place() {
    let key = fake_anthropic_key();
    let result = after_tool(&format!("found {key} in .env")).await;
    assert!(!result.contains(&key), "{result}");
    assert_eq!(
        result,
        format!("found [redacted:api_key] in .env\n({HIDDEN_NOTE})")
    );
}

/// The note rides in the envelope, whose code and data stay, and is not
/// itself scrubbed by the passes that follow.
#[tokio::test]
async fn a_scrubbed_envelope_says_that_something_was_hidden() {
    let envelope = serde_json::json!({
        "code": "error",
        "data": {"output": fake_anthropic_key()},
        "error": "exit 1",
    });
    let mut result = after_tool(&envelope.to_string()).await;
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&result).expect("an envelope"),
        serde_json::json!({
            "code": "error",
            "data": {"output": "[redacted:api_key]"},
            "error": "exit 1",
            "note": HIDDEN_NOTE,
        })
    );
    let noted = result.clone();
    assert_eq!(redaction::scrub_text(&mut result), 0);
    assert_eq!(result, noted);
    assert_eq!(redaction::find_marks(HIDDEN_NOTE).next(), None);
}

/// A note after an array leaves it no whole document: the request scrub still
/// reads it as one, and leaves its source lines alone.
#[tokio::test]
async fn a_noted_array_stays_as_it_is_at_the_request_scrub() {
    let source = "secrets::Rule::GenericSecret => true,\n379: api_key: Option<String>,";
    let array = serde_json::json!([{"text": source}, {"text": fake_anthropic_key()}]);
    let result = after_tool(&array.to_string()).await;
    assert!(result.ends_with(&format!("]\n({HIDDEN_NOTE})")), "{result}");
    let mut again = result.clone();
    assert_eq!(redaction::scrub_text(&mut again), 0);
    assert_eq!(again, result);
}

#[tokio::test]
async fn a_result_with_nothing_hidden_has_no_note() {
    let clean = r#"{"code":"ok","data":{"output":"done"}}"#;
    assert_eq!(after_tool(clean).await, clean);
}
