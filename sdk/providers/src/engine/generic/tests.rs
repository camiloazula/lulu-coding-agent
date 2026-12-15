//! The generic adapter: the metadata it parses, the sentinels it ignores, overflows.

use super::*;

fn info(id: &str, tokens: usize, source: LimitSource) -> ListedModel {
    ListedModel {
        id: id.to_string(),
        context_window: Some(Limit::new(tokens, source)),
    }
}

#[test]
fn parses_endpoint_context_metadata() {
    let value = serde_json::json!({
        "data": [
            { "id": "small", "max_model_len": 8192 },
            { "id": "claude", "max_input_tokens": 200_000 }
        ]
    });
    assert_eq!(
        parse_model_infos(&value),
        vec![
            info("small", 8192, LimitSource::Engine),
            info("claude", 200_000, LimitSource::Engine),
        ]
    );
}

#[test]
fn parses_ollama_native_tags_metadata() {
    let value = serde_json::json!({
        "models": [
            {
                "name": "qwen3.6:latest",
                "model": "qwen3.6:latest",
                "details": {
                    "context_length": 262_144,
                    "embedding_length": 2048
                }
            }
        ]
    });
    assert_eq!(
        parse_model_infos(&value),
        vec![info("qwen3.6:latest", 262_144, LimitSource::Engine)]
    );
}

#[test]
fn parses_single_server_props_with_default_id() {
    let value = serde_json::json!({
        "default_generation_settings": {
            "n_ctx": 131_072
        }
    });
    assert_eq!(
        parse_model_infos_with_default_id(&value, "loaded-model"),
        vec![info("loaded-model", 131_072, LimitSource::Engine)]
    );
}

/// An enforced field wins over a training maximum in the same object, and
/// a training maximum alone is labelled as one.
#[test]
fn an_enforced_window_wins_over_a_training_maximum() {
    // LM Studio's `/api/v0/models`: the loaded length is enforced.
    let lm_studio = serde_json::json!({
        "id": "m", "max_context_length": 262_144, "loaded_context_length": 8_192
    });
    assert_eq!(
        window_from_value(&lm_studio),
        Some(Limit::new(8_192, LimitSource::Engine))
    );
    // llama.cpp's `/v1/models` item: `meta.n_ctx`, not `meta.n_ctx_train`.
    let llama = serde_json::json!({
        "id": "m", "meta": { "n_ctx_train": 262_144, "n_ctx": 65_536 }
    });
    assert_eq!(
        window_from_value(&llama),
        Some(Limit::new(65_536, LimitSource::Engine))
    );
    // A single-model `/info` (TGI's): the window, not the input limit one below it.
    let tgi = serde_json::json!({ "max_input_tokens": 32_767, "max_total_tokens": 32_768 });
    assert_eq!(
        window_from_value(&tgi),
        Some(Limit::new(32_768, LimitSource::Engine))
    );
    // Only a training maximum: used, but labelled.
    let tabby = serde_json::json!({ "id": "m", "meta": { "n_ctx_train": 131_072 } });
    assert_eq!(
        window_from_value(&tabby),
        Some(Limit::new(131_072, LimitSource::TrainingMax))
    );
}

#[test]
fn ignores_tokenizer_sentinel() {
    let value = serde_json::json!({
        "model_max_length": 1_000_000_000_000_000_019_884_624_838_656_f64
    });
    assert_eq!(window_from_value(&value), None);
}

#[test]
fn ignores_zero_because_it_is_the_unknown_sentinel() {
    let value = serde_json::json!({ "context_window": 0 });
    assert_eq!(window_from_value(&value), None);
}

/// The window each engine's recorded overflow error names.
#[test]
fn an_overflow_error_names_its_window() {
    let fixture = |path: &str| {
        std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/engines")
                .join(path),
        )
        .expect("read a fixture")
    };
    for (path, window) in [
        ("llamacpp/error-overflow.json", 262_144),
        ("llamacpp/error-overflow-anthropic.json", 262_144),
        ("llamacpp/error-history-over-window.json", 8_192),
        ("vllm/error-overflow.json", 32_768),
        ("omlx/error-overflow.json", 262_144),
        ("generic/localai-error-overflow.json", 8_192),
        ("sglang/error-overflow.json", 32_768),
        ("lmstudio/error-overflow.txt", 30_000),
        ("generic/tgi-error-overflow.json", 32_768),
    ] {
        assert_eq!(overflow_window(&fixture(path)), Some(window), "{path}");
    }
    assert_eq!(overflow_window(r#"{"error":{"message":"too long"}}"#), None);
}
