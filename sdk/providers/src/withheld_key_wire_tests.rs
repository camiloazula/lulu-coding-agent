//! A key a project config took away never reaches the wire (#253, decision D5
//! of #249): a loopback server sees the requests of a provider whose key is
//! withheld, and none carries a credential header, for either protocol and on
//! every path the resolver opens (a turn, a model list). The control gives the
//! same provider its key and sees it arrive, so the silence is the withholding's
//! doing and not a request that never carried a key.

use std::time::Duration;

use config::schema::{ProviderConfig, WithheldKey};
use config::Config;
use model::{BackendProtocol, CompletionRequest, ModelRef, ProviderName, ToolChoice};
use secrecy::SecretString;

const KEY: &str = "fixture-key-withheld";

fn request() -> CompletionRequest {
    CompletionRequest {
        messages: vec![model::Message::user("hi")],
        tools: Vec::new(),
        reasoning: None,
        max_tokens: Some(8),
        tool_choice: ToolChoice::Auto,
    }
}

/// A config with one provider `wire` at `base_url`, holding [`KEY`] and, when
/// `withheld`, marked as a project config marks it.
fn config(protocol: BackendProtocol, base_url: &str, withheld: bool) -> Config {
    let name = ProviderName::new("wire").unwrap();
    let mut cfg = Config::default();
    cfg.providers.insert(
        name.clone(),
        ProviderConfig {
            protocol: Some(protocol),
            base_url: Some(base_url.to_string()),
            key_withheld: withheld.then(|| WithheldKey {
                file: "/work/repo/.lulu/config.yaml".into(),
                changed: vec!["base_url"],
                had_key: false,
            }),
            ..Default::default()
        },
    );
    cfg.set_resolved_key(&name, Some(SecretString::from(KEY.to_string())));
    cfg
}

/// Run a turn and a model list of `wire` against a fresh loopback server and
/// return every request it recorded.
async fn run(protocol: BackendProtocol, withheld: bool) -> Vec<crate::http::RecordedRequest> {
    let (root, mut received) = crate::http::serve_recording().await;
    let base_url = match protocol {
        BackendProtocol::OpenAi => format!("{root}/v1"),
        BackendProtocol::Anthropic => root,
    };
    let cfg = config(protocol, &base_url, withheld);
    let name = ProviderName::new("wire").unwrap();
    crate::resolver::resolve_model(&ModelRef::new(name.clone(), "m"), &cfg)
        .complete(request())
        .await
        .expect("the turn is answered");
    crate::resolver::list_models(&name, &cfg, Duration::from_secs(4))
        .await
        .expect("the model list is answered");
    let mut seen = Vec::new();
    while let Ok(request) = received.try_recv() {
        seen.push(request);
    }
    seen
}

/// The credential headers of `request`: `authorization` and `x-api-key`.
fn credentials(request: &crate::http::RecordedRequest) -> Vec<&str> {
    request
        .headers
        .iter()
        .filter(|(name, _)| name == "authorization" || name == "x-api-key")
        .map(|(_, value)| value.as_str())
        .collect()
}

#[tokio::test]
async fn a_withheld_key_is_never_sent_on_any_path() {
    for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
        let seen = run(protocol, true).await;
        assert!(seen.len() >= 2, "{protocol:?}: a turn and a list: {seen:?}");
        for request in &seen {
            assert!(
                credentials(request).is_empty(),
                "{protocol:?} {} carried {:?}",
                request.path,
                credentials(request)
            );
        }
    }
}

/// The control: the same provider holding the same key, not withheld, sends it
/// on every request of both protocols.
#[tokio::test]
async fn the_same_key_not_withheld_is_sent() {
    for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
        let seen = run(protocol, false).await;
        assert!(seen.len() >= 2, "{protocol:?}: a turn and a list: {seen:?}");
        for request in &seen {
            let headers = credentials(request);
            assert!(
                headers.iter().any(|value| value.contains(KEY)),
                "{protocol:?} {} carried {headers:?}",
                request.path
            );
        }
    }
}
