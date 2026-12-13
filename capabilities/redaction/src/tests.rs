//! The redaction capability's kind, config and `after_tool` scrub.

use capabilities_core::{CapabilityContext, CapabilityKind, ToolResultHooks};

use super::*;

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

#[tokio::test]
async fn after_tool_scrubs_the_result_in_place() {
    let key = fake_anthropic_key();
    let mut result = format!("found {key} in .env");
    RedactionCapability {}
        .after_tool(
            &CapabilityContext::detached(),
            "read",
            &serde_json::Value::Null,
            &mut result,
        )
        .await;
    assert!(!result.contains(&key), "{result}");
    assert_eq!(result, "found [redacted:api_key] in .env");
}
