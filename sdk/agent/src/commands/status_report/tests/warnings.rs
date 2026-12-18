//! The warnings of a report, each compared whole: no model, a provider that
//! cannot be used, a cloud provider with no key (each of the three ways out),
//! a local `OpenAI` endpoint with strict tools on and with no grammar, a high
//! temperature, and grounding off with and without a model.

use super::*;

/// The warnings of the report on `cfg`.
async fn warnings_of(cfg: &Config) -> Vec<String> {
    status_report(cfg, None, 0, Vec::new(), None, &[])
        .await
        .warnings
}

/// `cfg` with `model` selected.
fn on(model: &str) -> Config {
    Config {
        model: Some(model.parse().unwrap()),
        ..Config::default()
    }
}

/// A local `OpenAI` endpoint, `local`, selected, with `strict` tools.
fn local(strict: Option<bool>) -> Config {
    let mut cfg = on("local:small");
    cfg.add_provider(
        ProviderName::new("local").unwrap(),
        config::schema::ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some("http://127.0.0.1:8000/v1".to_string()),
            constrain_tools: strict,
            ..config::schema::ProviderConfig::default()
        },
    );
    cfg
}

/// `local` as [`local`] makes it, with a grammar configured and strict
/// tools off: nothing of the endpoint to warn about.
fn quiet_local() -> Config {
    let mut cfg = local(Some(false));
    if let Some(provider) = cfg.providers.get_mut(&ProviderName::new("local").unwrap()) {
        provider.extra_body = Some(serde_json::Map::new());
    }
    cfg
}

/// `cfg` with the grounding capability off.
fn without_grounding(mut cfg: Config) -> Config {
    cfg.capabilities
        .entry("grounding".to_string())
        .or_default()
        .enabled = false;
    cfg
}

#[tokio::test]
async fn no_model_says_to_choose_one() {
    assert_eq!(
        warnings_of(&Config::default()).await,
        ["No model configured; choose one with /model before starting a turn."]
    );
}

#[tokio::test]
async fn a_provider_that_cannot_be_used_says_why() {
    assert_eq!(
        warnings_of(&on("nowhere:some-model")).await,
        [
            "Provider `nowhere` cannot be used: no provider named \"nowhere\" is configured \
             (configured: ).",
            "No API key for `nowhere`; cloud calls will fail. Set it in /provider.",
        ]
    );
}

/// The three ways out of a cloud provider with no key: no keyring, a key
/// that is not used, and the plain one.
#[tokio::test]
async fn a_cloud_provider_with_no_key_says_how_to_give_one() {
    let mut no_keyring = on("openai:gpt-x");
    no_keyring.set_keyring_unavailable(true);
    assert_eq!(
        warnings_of(&no_keyring).await,
        [
            "No API key for `openai`; cloud calls will fail. No OS keyring on this machine. \
             Set OPENAI_API_KEY in the environment instead."
        ]
    );

    let mut refused = on("openai:gpt-x");
    refused.held_keys.refused_keys.insert(
        ProviderName::openai(),
        config::credentials::KeyRefusal::Unreadable,
    );
    assert_eq!(
        warnings_of(&refused).await,
        [
            "No API key for `openai`; cloud calls will fail. The saved key could not be read; \
             enter it again in /provider."
        ]
    );

    assert_eq!(
        warnings_of(&on("openai:gpt-x")).await,
        ["No API key for `openai`; cloud calls will fail. Set it in /provider."]
    );
}

#[tokio::test]
async fn a_local_openai_endpoint_warns_of_strict_tools_and_no_grammar() {
    let grammar = "No grammar or guided decoding is configured for the local endpoint; weak \
                   models may emit malformed tool calls.";
    assert_eq!(
        warnings_of(&local(Some(true))).await,
        [
            "Local OpenAI endpoint has strict tools on; some servers reject strict schema mode.",
            grammar,
        ]
    );
    assert_eq!(warnings_of(&local(None)).await, [grammar]);
    assert!(warnings_of(&quiet_local()).await.is_empty());
}

#[tokio::test]
async fn a_high_temperature_says_what_is_reliable() {
    let mut cfg = quiet_local();
    let model: ModelRef = "local:small".parse().unwrap();
    cfg.set_model_settings(
        &model,
        model::ModelSettings {
            temperature: Some(0.9),
            ..model::ModelSettings::default()
        },
    );
    assert_eq!(
        warnings_of(&cfg).await,
        [
            "Temperature 0.9 is high for tool/code work; weak models are more reliable around \
             0.2-0.3."
        ]
    );
}

#[tokio::test]
async fn grounding_off_is_said_with_a_model_and_without() {
    let off = "Grounding is off; read-before-claim and execution-feedback guards are inactive.";
    assert_eq!(
        warnings_of(&without_grounding(Config::default())).await,
        [
            "No model configured; choose one with /model before starting a turn.",
            off,
        ]
    );
    assert_eq!(warnings_of(&without_grounding(quiet_local())).await, [off]);
}
