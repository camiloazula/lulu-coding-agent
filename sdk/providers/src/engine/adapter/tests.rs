//! The adapter's tests: each engine's window, its training maximum and its count endpoint.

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

fn engine(tokens: usize) -> ModelLimits {
    ModelLimits::with_window(tokens, LimitSource::Engine)
}

/// Each Tier 1 engine's recorded limits endpoint gives its enforced
/// window, never the training maximum beside it.
#[test]
fn each_engine_reports_its_enforced_window() {
    assert_eq!(
        omlx_limits(
            &json("omlx/models.json"),
            "NVIDIA-Nemotron-3.5-Lightning-30B-A3B-4bit"
        ),
        Some(engine(262_144))
    );
    // Splash: the served id and its alias, each its own item.
    for id in ["unsloth/Qwen4-35B-A3B-GGUF:UD-Q4_K_M", "qwen"] {
        assert_eq!(
            omlx_limits(&json("splash/models.json"), id),
            Some(engine(1_048_576)),
            "{id}"
        );
    }
    assert_eq!(
        ollama_limits(&json("ollama/api-ps.json"), "qwen3-coder:30b"),
        Some(engine(32_768)),
        "the runtime num_ctx, not the GGUF training maximum"
    );
    // Live: `ornith-1.5:35b` loaded at the 32,768-token window.
    assert_eq!(
        ollama_limits(&json("ollama/api-ps-live.json"), "ornith-1.5:35b"),
        Some(engine(32_768))
    );
    assert_eq!(
        lm_studio_limits(
            &json("lmstudio/api-v1-models.json"),
            "google/gemma-4-26b-a4b"
        )
        .and_then(|limits| limits.window),
        engine(4_096).window,
        "the loaded length, not max_context_length"
    );
    assert_eq!(
        llama_cpp_limits(&json("llamacpp/props.json")),
        Some(engine(262_144))
    );
    assert_eq!(
        llama_cpp_limits(&json("llamacpp/props-gpt-oss.json")),
        Some(engine(131_072))
    );
}

/// Nothing enforced to read: an unloaded Ollama model is unknown, and an
/// unloaded LM Studio model has only its training maximum, labelled so.
#[test]
fn an_unloaded_model_is_unknown_or_its_training_maximum() {
    assert_eq!(
        ollama_limits(&json("ollama/api-ps.json"), "not-loaded"),
        None
    );
    assert_eq!(
        lm_studio_limits(&json("lmstudio/api-v1-models.json"), "deepseek-r1"),
        Some(ModelLimits::with_window(131_072, LimitSource::TrainingMax))
    );
    assert_eq!(
        llama_cpp_limits(&serde_json::json!({ "default_generation_settings": { "n_ctx": 0 } })),
        None,
        "router mode's bare /props reads 0"
    );
}

/// Ollama names models with their tag; one asked for without a tag is
/// its `:latest`, and a namespaced name is tagged after its last `/`.
#[test]
fn ollama_matches_an_untagged_model_to_latest() {
    let ps = serde_json::json!({ "models": [
        { "name": "qwen3-coder:latest", "model": "qwen3-coder:latest", "context_length": 8_192 },
        { "name": "hf.co/org/m:Q4", "model": "hf.co/org/m:Q4", "context_length": 4_096 }
    ]});
    assert_eq!(ollama_limits(&ps, "qwen3-coder"), Some(engine(8_192)));
    assert_eq!(
        ollama_limits(&ps, "qwen3-coder:latest"),
        Some(engine(8_192))
    );
    assert_eq!(ollama_limits(&ps, "hf.co/org/m:Q4"), Some(engine(4_096)));
    assert_eq!(ollama_limits(&ps, "hf.co/org/m"), None, "a different tag");
}

/// LM Studio: the instance the model id names, whichever model it
/// belongs to, wins over the first instance of a model by key.
#[test]
fn lm_studio_reads_the_instance_the_id_names() {
    let models = serde_json::json!({ "models": [{
        "key": "qwen", "max_context_length": 262_144,
        "loaded_instances": [
            { "id": "qwen", "config": { "context_length": 4_096 } },
            { "id": "qwen:2", "config": { "context_length": 32_768 } }
        ]
    }]});
    let window = |model| lm_studio_limits(&models, model).and_then(|limits| limits.window);
    assert_eq!(window("qwen:2"), engine(32_768).window);
    assert_eq!(window("qwen"), engine(4_096).window);
}

/// The training maximum rides beside a loaded window where the engine's
/// answer names it: LM Studio's `max_context_length`, llama.cpp's
/// `meta.n_ctx_train` for the model asked for (by id or alias, or the only
/// one listed), Ollama's `<architecture>.context_length`. Never a made-up
/// number: a model the list does not name, or an answer without one, has none.
#[test]
fn the_training_maximum_is_carried_where_the_engine_names_it() {
    let loaded = lm_studio_limits(
        &json("lmstudio/api-v1-models.json"),
        "google/gemma-4-26b-a4b",
    )
    .expect("a loaded instance");
    assert_eq!(loaded.window, engine(4_096).window);
    assert_eq!(loaded.training_max, Some(262_144));

    let models = json("llamacpp/models.json");
    let gguf = "Qwen3-Coder-30B-A3B-Instruct-Q4_K_M.gguf";
    assert_eq!(llama_cpp_training_max(&models, gguf), Some(262_144));
    assert_eq!(
        llama_cpp_training_max(&models, "unlisted"),
        Some(262_144),
        "the only model listed is the one served"
    );
    let router = serde_json::json!({ "data": [
        { "id": "a", "aliases": ["alpha"], "meta": { "n_ctx_train": 8_192 } },
        { "id": "b", "meta": { "n_ctx_train": 32_768 } }
    ]});
    assert_eq!(llama_cpp_training_max(&router, "alpha"), Some(8_192));
    assert_eq!(llama_cpp_training_max(&router, "b"), Some(32_768));
    assert_eq!(
        llama_cpp_training_max(&router, "c"),
        None,
        "several models, none the one asked for"
    );

    let show = json("ollama/api-show.json");
    assert_eq!(ollama_training_max(&show), Some(262_144));
    let no_architecture = serde_json::json!({ "model_info": { "qwen3moe.context_length": 1 } });
    assert_eq!(ollama_training_max(&no_architecture), None);
}

#[test]
fn count_endpoints_answer_with_their_field() {
    let field = |engine, provider| count_endpoint(engine, provider).map(|end| end.field);
    assert_eq!(counted(&json("omlx/count.json"), "input_tokens"), Some(288));
    assert_eq!(
        counted(&json("llamacpp/count.json"), "input_tokens"),
        Some(13)
    );
    assert_eq!(
        counted(&json("llamacpp/count-anthropic.json"), "input_tokens"),
        Some(13)
    );
    assert_eq!(
        counted(&json("splash/count.json"), "input_tokens"),
        Some(24)
    );
    assert_eq!(
        counted(&json("splash/count-anthropic.json"), "input_tokens"),
        Some(25)
    );
    assert_eq!(
        count_endpoint(Engine::Splash, BackendProtocol::OpenAi).map(|end| end.path),
        Some("v1/chat/completions/count_tokens")
    );
    assert_eq!(
        field(Engine::Splash, BackendProtocol::OpenAi),
        Some("input_tokens")
    );
    assert_eq!(
        count_endpoint(Engine::Splash, BackendProtocol::Anthropic),
        Some(MESSAGES_COUNT)
    );
    assert_eq!(counted(&json("vllm/tokenize.json"), "count"), Some(55));
    assert_eq!(counted(&json("sglang/tokenize.json"), "count"), Some(13));
    assert_eq!(
        counted(&json("anthropic/count.json"), "input_tokens"),
        Some(2_095)
    );
    assert_eq!(
        count_endpoint(Engine::Omlx, BackendProtocol::Anthropic),
        Some(MESSAGES_COUNT)
    );
    assert_eq!(count_endpoint(Engine::Omlx, BackendProtocol::OpenAi), None);
    assert_eq!(
        count_endpoint(Engine::LlamaCpp, BackendProtocol::OpenAi).map(|end| end.path),
        Some("v1/chat/completions/input_tokens")
    );
    for engine in [Engine::Vllm, Engine::Sglang] {
        assert_eq!(field(engine, BackendProtocol::OpenAi), Some("count"));
        assert_eq!(
            field(engine, BackendProtocol::Anthropic),
            Some("input_tokens")
        );
    }
    assert_eq!(
        count_endpoint(Engine::Anthropic, BackendProtocol::Anthropic),
        Some(MESSAGES_COUNT)
    );
    for engine in [
        Engine::Ollama,
        Engine::OpenAi,
        Engine::OpenRouter,
        Engine::Generic,
    ] {
        assert_eq!(
            count_endpoint(engine, BackendProtocol::OpenAi),
            None,
            "{engine:?}"
        );
    }
}

/// `vLLM` and `SGLang` list the window they enforce; a `LoRA` adapter names
/// none of its own and serves its base model's.
#[test]
fn served_engines_report_max_model_len() {
    assert_eq!(
        served_limits(&json("vllm/models.json"), "RedHatAI/Qwen3.8-27B-INT4"),
        Some(engine(32_768))
    );
    // Live: SGLang serves the model under the path it was launched
    // with, at the `--context-length` it was given.
    assert_eq!(
        served_limits(
            &json("sglang/models.json"),
            "/Users/camilo/Development/sglang/overlays/ornith35-text"
        ),
        Some(engine(32_768))
    );
    let lora = serde_json::json!({ "data": [
        { "id": "base", "max_model_len": 32_768, "parent": null },
        { "id": "sql-lora", "max_model_len": null, "parent": "base" }
    ]});
    assert_eq!(served_limits(&lora, "sql-lora"), Some(engine(32_768)));
    assert_eq!(served_limits(&lora, "absent"), None);
}

/// `SGLang`'s scheduler limit is the prompt limit only when it is below
/// the window.
#[test]
fn sglang_scheduler_limit_tightens_the_prompt() {
    // Live: a 32,768 window and `max_req_input_len` 32,762, the
    // documented `context_len - 6`.
    let base = engine(32_768);
    let info = json("sglang/server-info.json");
    let tightened = sglang_limits(base, Some(&info));
    assert_eq!(tightened.window, base.window);
    assert_eq!(
        tightened.input,
        Some(model::Limit::new(32_762, LimitSource::Engine))
    );
    let roomy = serde_json::json!({ "max_req_input_len": 32_766 });
    assert_eq!(
        sglang_limits(base, Some(&roomy)).input,
        Some(model::Limit::new(32_766, LimitSource::Engine))
    );
    let none = serde_json::json!({ "max_req_input_len": 50_000 });
    assert_eq!(sglang_limits(base, Some(&none)).input, None);
    assert_eq!(sglang_limits(base, None), base);
}

/// A thread that panicked while it held a recording server's log changes
/// nothing: the next exchange is kept, and every one is read back in order.
#[tokio::test]
async fn a_recording_whose_lock_is_poisoned_keeps_every_exchange() {
    let (root, _received) = crate::http::serve_recording().await;
    let server = Server::new(BackendProtocol::OpenAi, &root, None).recording();
    server.get("v1/models", &[]).await.expect("an answer");
    let log = server.log.as_ref().expect("a recording server");
    std::thread::scope(|scope| {
        let holder = scope.spawn(|| {
            let _held = log.lock();
            std::panic::resume_unwind(Box::new("the holder fails"));
        });
        assert!(holder.join().is_err(), "the holder panicked");
    });
    assert!(log.is_poisoned());
    server.get("api/version", &[]).await.expect("an answer");
    let paths: Vec<String> = server
        .exchanges()
        .into_iter()
        .map(|exchange| exchange.path)
        .collect();
    assert_eq!(paths, ["v1/models", "api/version"]);
}
