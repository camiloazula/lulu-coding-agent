//! The levels a frontend offers for a model are the ones its endpoint's
//! model list published for it, per model: a model that lists some takes
//! those, one that lists effort unsupported takes none (so effort is
//! unavailable, not "no model"), and one the list does not name keeps the
//! protocol's levels. Read through a loopback list, the way the agent reads
//! a cloud's.

use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// The model list the endpoint publishes: `partial` takes three of the five
/// levels, `plain` lists effort unsupported.
fn published() -> String {
    let level = |supported: bool| serde_json::json!({ "supported": supported });
    serde_json::json!({
        "data": [
            {
                "id": "partial",
                "max_input_tokens": 200_000,
                "max_tokens": 64_000,
                "capabilities": {
                    "effort": {
                        "supported": true,
                        "low": level(true),
                        "medium": level(true),
                        "high": level(false),
                        "xhigh": level(true),
                        "max": level(false),
                    },
                    "thinking": { "supported": true, "types": {
                        "adaptive": level(true), "enabled": level(false) } }
                }
            },
            {
                "id": "plain",
                "max_input_tokens": 200_000,
                "max_tokens": 64_000,
                "capabilities": {
                    "effort": { "supported": false },
                    "thinking": { "supported": true, "types": {
                        "adaptive": level(false), "enabled": level(true) } }
                }
            }
        ],
        "has_more": false
    })
    .to_string()
}

/// A provider, `cloud`, on the Anthropic protocol, whose endpoint is a
/// loopback that answers every request with `list`, its engine detected.
async fn served(list: String) -> (Config, ProviderName) {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = vec![0_u8; 8192];
            let _ = socket.read(&mut buf).await;
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{list}",
                list.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    let mut cfg = Config::default();
    let name = ProviderName::new("cloud").unwrap();
    cfg.providers.insert(
        name.clone(),
        config::schema::ProviderConfig {
            protocol: Some(BackendProtocol::Anthropic),
            base_url: Some(endpoint.clone()),
            engine: Some(model::EngineChoice::Named(model::Engine::Anthropic)),
            ..Default::default()
        },
    );
    providers::engine::ensure_detected(
        BackendProtocol::Anthropic,
        &endpoint,
        None,
        model::EngineChoice::Named(model::Engine::Anthropic),
        false,
    )
    .await;
    (cfg, name)
}

/// The provider's list read for each model it names, as the agent reads a
/// cloud's.
async fn read_list(cfg: &Config, provider: &ProviderName) {
    let endpoint = cfg.providers[provider]
        .base_url
        .clone()
        .expect("served gives the provider its endpoint");
    for id in ["partial", "plain"] {
        providers::engine::read_engine_limits(BackendProtocol::Anthropic, &endpoint, None, id)
            .await
            .expect("listed");
    }
}

/// Before the list is read, lulu cannot tell for any model; once it is
/// read, a model takes the levels it lists, none where it lists effort
/// unsupported, and one the list does not name is unknown. Both halves are
/// one endpoint's: the levels read are kept per endpoint for the process.
#[tokio::test]
async fn a_model_takes_the_levels_its_read_list_publishes() {
    let (cfg, name) = served(published()).await;
    let reference = |id: &str| model::ModelRef {
        provider: name.clone(),
        id: id.to_string(),
    };
    for id in ["partial", "plain", "unlisted"] {
        assert!(effort_levels_for(&cfg, &reference(id)).is_empty(), "{id}");
        assert_eq!(
            effort_unavailable(&cfg, &reference(id)),
            Some(EffortUnavailable::Unknown),
            "{id}"
        );
    }
    read_list(&cfg, &name).await;
    assert_eq!(
        effort_levels_for(&cfg, &reference("partial")),
        ["low", "medium", "xhigh"]
    );
    assert!(effort_levels_for(&cfg, &reference("plain")).is_empty());
    assert_eq!(
        effort_unavailable(&cfg, &reference("plain")),
        Some(EffortUnavailable::Unsupported),
        "its list says it takes none"
    );
    assert_eq!(effort_unavailable(&cfg, &reference("partial")), None);
    assert_eq!(
        effort_unavailable(&cfg, &reference("unlisted")),
        Some(EffortUnavailable::Unknown),
        "a model the list does not name is unknown"
    );
}

/// The person's declaration fills in only what no list answers, and the
/// level shown is the one the request sends.
#[tokio::test]
async fn a_declaration_fills_in_only_what_no_list_answers() {
    let (mut cfg, name) = served(published()).await;
    read_list(&cfg, &name).await;
    let reference = |id: &str| model::ModelRef {
        provider: name.clone(),
        id: id.to_string(),
    };
    // The person's declaration fills in only what no list answers: the
    // unlisted model takes it, the published list still wins, and a model
    // whose list says it takes none stays so.
    cfg.providers.get_mut(&name).unwrap().effort_levels = Some(vec!["low".into(), "high".into()]);
    assert_eq!(
        effort_levels_for(&cfg, &reference("unlisted")),
        ["low", "high"]
    );
    assert_eq!(
        effort_levels_for(&cfg, &reference("partial")),
        ["low", "medium", "xhigh"]
    );
    assert!(effort_levels_for(&cfg, &reference("plain")).is_empty());
    // The level shown is the one the request sends: the nearest the model
    // takes, and as it is where the model has no list or takes none.
    assert_eq!(effort_shown(&cfg, &reference("partial"), "high"), "medium");
    assert_eq!(effort_shown(&cfg, &reference("partial"), "max"), "xhigh");
    assert_eq!(effort_shown(&cfg, &reference("partial"), "low"), "low");
    assert_eq!(effort_shown(&cfg, &reference("plain"), "high"), "high");
    // The unlisted model shows the nearest of what the person declared.
    assert_eq!(effort_shown(&cfg, &reference("unlisted"), "medium"), "low");
    assert_eq!(effort_shown(&cfg, &reference("unlisted"), "xhigh"), "high");
    // No protocol: not "unavailable", there is no model to speak of.
    let stray = model::ModelRef {
        provider: ProviderName::new("Stray").unwrap(),
        id: "m".to_string(),
    };
    assert_eq!(effort_unavailable(&cfg, &stray), None);
}
