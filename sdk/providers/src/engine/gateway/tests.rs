//! The `OpenRouter` gateway: its endpoints' limits and path, listed windows, compression.

use super::*;

fn json(path: &str) -> Value {
    serde_json::from_str(
        &std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/engines")
                .join(path),
        )
        .unwrap_or_else(|error| panic!("{path}: {error}")),
    )
    .unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn engine(tokens: usize) -> Limit {
    Limit::new(tokens, LimitSource::Engine)
}

#[test]
fn openrouter_reads_the_routed_endpoints_limits() {
    let limits = openrouter_limits(&json("openrouter/endpoints.json")).expect("one endpoint");
    assert_eq!(limits.window, Some(engine(8_192)));
    assert_eq!(limits.output_cap, Some(engine(4_096)));
    assert_eq!(limits.input, None, "a prompt limit equal to the window");
}

/// The smallest among the endpoints that are up: any of them may serve
/// the request. One that is down does not count.
#[test]
fn openrouter_takes_the_smallest_endpoint_that_is_up() {
    let endpoints = serde_json::json!({ "data": { "endpoints": [
        { "context_length": 131_072, "max_completion_tokens": 16_384, "max_prompt_tokens": null, "status": 0 },
        { "context_length": 32_768, "max_completion_tokens": null, "max_prompt_tokens": 30_000, "status": 0 },
        { "context_length": 8_192, "max_completion_tokens": 2_048, "max_prompt_tokens": null, "status": -2 }
    ]}});
    let limits = openrouter_limits(&endpoints).expect("endpoints");
    assert_eq!(limits.window, Some(engine(32_768)));
    assert_eq!(limits.input, Some(engine(30_000)));
    assert_eq!(limits.output_cap, Some(engine(16_384)));
    assert_eq!(
        openrouter_limits(&serde_json::json!({ "data": { "endpoints": [] } })),
        None
    );
}

#[test]
fn openrouter_endpoints_path_names_author_and_slug() {
    assert_eq!(
        openrouter_endpoints_path("openai/gpt-4").as_deref(),
        Some("v1/models/openai/gpt-4/endpoints")
    );
    assert_eq!(
        openrouter_endpoints_path("meta-llama/llama-4:free").as_deref(),
        Some("v1/models/meta-llama/llama-4:free/endpoints")
    );
    assert_eq!(openrouter_endpoints_path("gpt-4"), None);
}

/// Only `OpenRouter`'s catalog is a gateway's: every other engine's
/// listed window is its own word.
#[test]
fn only_openrouters_listed_windows_are_advertised() {
    assert!(lists_advertised_windows(Engine::OpenRouter));
    for engine in Engine::ALL {
        assert_eq!(
            lists_advertised_windows(engine),
            engine == Engine::OpenRouter,
            "{engine:?}"
        );
    }
}

#[test]
fn openrouter_requests_turn_compression_off_once() {
    let mut body = serde_json::json!({ "model": "openai/gpt-4" });
    openrouter_disable_compression(&mut body);
    openrouter_disable_compression(&mut body);
    assert_eq!(
        body["plugins"],
        serde_json::json!([{ "id": "context-compression", "enabled": false }])
    );
    // A request that names the plugin keeps its own choice.
    let mut chosen = serde_json::json!({
        "plugins": [{ "id": "web" }, { "id": "context-compression", "enabled": true }]
    });
    openrouter_disable_compression(&mut chosen);
    assert_eq!(chosen["plugins"].as_array().map(Vec::len), Some(2));
}
