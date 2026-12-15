//! Tier 1 adapters against loopback servers replaying each engine's
//! recorded answers: the engine is detected, its limits
//! are read as the engine's own (never the training maximum), its count
//! endpoint is used where it has one, and its overflow and out-of-memory
//! bodies are classified.

use model::{BackendProtocol, Engine, EngineChoice, Limit, LimitSource, ModelError};
use secrecy::SecretString;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::engine::{count_request_tokens, ensure_detected, read_engine_limits};

pub(super) fn fixture(path: &str) -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/engines")
            .join(path),
    )
    .unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// A loopback server answering each path in `routes` with its fixture (404
/// otherwise), every answer carrying `server` as its `Server` header.
async fn serve(routes: Vec<(&'static str, String)>, server: &'static str) -> String {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind the engine server");
    let addr = listener.local_addr().expect("listener addr");
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = vec![0_u8; 64 * 1024];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]).to_string();
            // The full path first (a route may name its query), then the
            // bare path.
            let full = request.split_whitespace().nth(1).unwrap_or("/").to_string();
            let bare = full.split('?').next().unwrap_or("/").to_string();
            let (status, body) = routes
                .iter()
                .find(|(route, _)| *route == full)
                .or_else(|| routes.iter().find(|(route, _)| *route == bare))
                .map_or((404, String::new()), |(_, body)| (200, body.clone()));
            let response = format!(
                "HTTP/1.1 {status} X\r\nserver: {server}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    format!("http://{addr}/v1")
}

pub(super) fn engine_window(tokens: usize) -> Limit {
    Limit::new(tokens, LimitSource::Engine)
}

pub(super) fn http_error(status: u16, path: &str) -> ModelError {
    crate::http::classify_http_error(status, &reqwest::header::HeaderMap::new(), &fixture(path))
}

#[tokio::test]
async fn omlx() {
    let key = SecretString::from("k");
    let base = serve(
        vec![
            ("/v1/models", fixture("omlx/models.json")),
            ("/v1/messages/count_tokens", fixture("omlx/count.json")),
        ],
        "uvicorn",
    )
    .await;
    let model = "NVIDIA-Nemotron-3.5-Lightning-30B-A3B-4bit";
    assert_eq!(
        ensure_detected(
            BackendProtocol::Anthropic,
            &base,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::Omlx
    );
    let limits = read_engine_limits(BackendProtocol::Anthropic, &base, &key, model)
        .await
        .expect("oMLX reports its window");
    assert_eq!(limits.window, Some(engine_window(262_144)));
    let request = serde_json::from_str(&fixture("omlx/count.request.json")).unwrap();
    assert_eq!(
        count_request_tokens(BackendProtocol::Anthropic, &base, &key, &request).await,
        Some(288)
    );
    assert!(matches!(
        http_error(400, "omlx/error-overflow.json"),
        ModelError::ContextOverflow {
            window: Some(262_144)
        }
    ));
    // Live, 2026-10-10 (#370): an override set while the server runs moves the
    // window at once, and the refusal names the new one.
    assert!(matches!(
        http_error(400, "omlx/error-overflow-override.json"),
        ModelError::ContextOverflow {
            window: Some(100_000)
        }
    ));
    assert!(matches!(
        http_error(400, "omlx/error-oom.json"),
        ModelError::ServerOutOfMemory { .. }
    ));
    assert!(matches!(
        http_error(507, "omlx/error-oom-load.json"),
        ModelError::ServerOutOfMemory { .. }
    ));
    // Live, 2026-10-10 (#369): on the paths probed the guard answered a plain
    // JSON 400, a stream included (it refused before the stream started), and
    // a model that does not fit was a 507 on a stream too.
    for name in [
        "omlx/error-oom-messages.json",
        "omlx/error-oom-chat-stream.json",
        "omlx/error-oom-messages-stream.json",
    ] {
        assert!(
            matches!(http_error(400, name), ModelError::ServerOutOfMemory { .. }),
            "{name}"
        );
    }
    assert!(matches!(
        http_error(507, "omlx/error-oom-load-stream.json"),
        ModelError::ServerOutOfMemory { .. }
    ));
    // Every 507 reads as out-of-memory, so pin what the recorded one says.
    let load =
        serde_json::from_str::<serde_json::Value>(&fixture("omlx/error-oom-load.json")).unwrap();
    let message = load["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("does not fit under the dynamic memory ceiling"),
        "{message}"
    );
}

/// What the oMLX live check of 2026-10-10 (#368, #370, #371) recorded, pinned
/// to the recorded answers: it checks the fixtures against the numbers
/// `docs/design/engines/omlx.md` quotes, not the document itself, and runs no
/// lulu code.
#[test]
fn omlx_live_answers_say_what_the_doc_says() {
    let json = |name: &str| serde_json::from_str::<serde_json::Value>(&fixture(name)).unwrap();

    // The count endpoint is under the chat prompt count when tools are sent
    // (about 9 tokens a tool on a Qwen-family template); with eight tools 72
    // tokens of 1,128.
    let counted = json("omlx/count-8-tools.json")["input_tokens"]
        .as_u64()
        .unwrap();
    let chat = json("omlx/chat-8-tools.json")["usage"]["prompt_tokens"]
        .as_u64()
        .unwrap();
    assert_eq!((counted, chat), (1_056, 1_128));
    assert!(counted < chat);

    // `tool_choice` required, a named function and Messages' `any` all
    // answered with plain text and no call, though tools were offered.
    for name in [
        "omlx/chat-tool-choice-required.json",
        "omlx/chat-tool-choice-named.json",
    ] {
        let message = &json(name)["choices"][0]["message"];
        assert!(
            message
                .get("tool_calls")
                .is_none_or(serde_json::Value::is_null),
            "{name}"
        );
        assert_eq!(json(name)["choices"][0]["finish_reason"], "stop", "{name}");
    }
    let any = json("omlx/messages-tool-choice-any.json");
    assert!(any["content"]
        .as_array()
        .unwrap()
        .iter()
        .all(|block| block["type"] != "tool_use"));

    // The window after the override: the list and the status both say 100,000
    // while the training maximum is untouched.
    let after = json("omlx/models-after-override.json");
    assert_eq!(after["data"][0]["max_model_len"], 100_000);
    let status = json("omlx/models-status-after-override.json");
    assert_eq!(status["models"][0]["max_context_window"], 100_000);
    assert_eq!(status["models"][0]["model_context_length"], 262_144);

    // A forced `list_dir` still got `read_file`, and `"none"` is the one that
    // works.
    let named = json("omlx/chat-tool-choice-named-call-likely.json");
    let calls = named["choices"][0]["message"]["tool_calls"]
        .as_array()
        .unwrap();
    assert_eq!(calls[0]["function"]["name"], "read_file");
    let none = json("omlx/chat-tool-choice-none-call-likely.json");
    assert!(none["choices"][0]["message"]
        .get("tool_calls")
        .is_none_or(serde_json::Value::is_null));

    // The thinking switch is not a guarantee: a run that asked for thinking
    // off still returned a "thinking" block, and the raw text of such a run
    // holds a stray close tag the model wrote after a draft answer.
    let raw = json("omlx/completion-stray-think-close.json");
    let text = raw["choices"][0]["text"].as_str().unwrap();
    assert!(text.contains("</think>") && !text.contains("<think>"));
    assert!(!text.trim_start().starts_with("Here's a thinking process"));

    // Over a stream (what lulu always uses) the draft is not filed as thinking:
    // no reasoning delta, and the content holds a wrong first answer and then
    // the real one.
    let mut streamed = String::new();
    for data in fixture("omlx/chat-stream-thinking-off-doubled.sse")
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .filter(|data| *data != "[DONE]")
    {
        let chunk: serde_json::Value = serde_json::from_str(data).unwrap();
        for choice in chunk["choices"].as_array().into_iter().flatten() {
            assert!(choice["delta"]
                .get("reasoning_content")
                .is_none_or(serde_json::Value::is_null));
            streamed.push_str(choice["delta"]["content"].as_str().unwrap_or_default());
        }
    }
    assert!(streamed.contains("26 sheep") && streamed.contains("25 sheep"));

    // The Messages stream does the same: text deltas only, two answers.
    let mut text = String::new();
    for data in fixture("omlx/messages-stream-thinking-off-doubled.sse")
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
    {
        let event: serde_json::Value = serde_json::from_str(data).unwrap();
        assert!(event["delta"].get("thinking").is_none());
        text.push_str(event["delta"]["text"].as_str().unwrap_or_default());
    }
    assert!(text.contains("36") && text.contains("25"));
    let leak = json("omlx/chat-thinking-off-leak.json");
    assert!(!leak["choices"][0]["message"]["reasoning_content"]
        .as_str()
        .unwrap_or_default()
        .is_empty());
    let leak = json("omlx/messages-thinking-off-leak.json");
    assert!(leak["content"]
        .as_array()
        .unwrap()
        .iter()
        .any(|block| block["type"] == "thinking"));
}

/// What `thinking_budget` did, from the recorded answers (#375): the server
/// capped the thinking, the model closed its own think block, and a streamed
/// answer is a single answer (no draft ahead of it). The figures
/// `docs/design/engines/omlx.md` quotes for the cap rest on these.
#[test]
fn omlx_thinking_budget_answers_say_what_the_doc_says() {
    let json = |path: &str| serde_json::from_str::<serde_json::Value>(&fixture(path)).unwrap();
    let reply = |path: &str| {
        let answer = json(path);
        let message = &answer["choices"][0]["message"];
        (
            message["reasoning_content"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            message["content"].as_str().unwrap_or_default().to_owned(),
        )
    };

    // Each request is the one that asked for the budget the file names.
    for (request, budget) in [
        ("omlx/chat-thinking-budget-64.request.json", 64),
        ("omlx/chat-thinking-budget-256.request.json", 256),
        ("omlx/chat-thinking-budget-64-ornith.request.json", 64),
        ("omlx/chat-stream-thinking-budget-64.request.json", 64),
    ] {
        let body = json(request);
        assert_eq!(body["thinking_budget"], budget, "{request}");
        assert!(body.get("chat_template_kwargs").is_none(), "{request}");
    }

    // The cap is real: the budget of 64 leaves far less reasoning than 256,
    // and the model still answers, with the right number, after it.
    let (short, short_answer) = reply("omlx/chat-thinking-budget-64.json");
    let (long, long_answer) = reply("omlx/chat-thinking-budget-256.json");
    assert!(
        !short.is_empty() && short.len() * 3 < long.len(),
        "{} against {}",
        short.len(),
        long.len()
    );
    // The doc scores the closing figure (the last bold number), not any 25 in
    // the reply.
    let bold_numbers = |text: &str| -> Vec<u32> {
        text.split("**")
            .skip(1)
            .step_by(2)
            .filter_map(|bold| bold.split_whitespace().next()?.parse().ok())
            .collect()
    };
    assert_eq!(bold_numbers(&short_answer).last(), Some(&25));
    assert_eq!(bold_numbers(&long_answer).last(), Some(&25));
    // A capped reply can open with a wrong figure and correct itself: this
    // Ornith 35B reply opens with a bold 18 and closes on 25.
    let (ornith, ornith_answer) = reply("omlx/chat-thinking-budget-64-ornith.json");
    assert!(ornith.len() < long.len());
    let figures = bold_numbers(&ornith_answer);
    assert_eq!(figures.first(), Some(&18), "{ornith_answer}");
    assert_eq!(figures.last(), Some(&25), "{ornith_answer}");

    // Streamed, as lulu sends it: the reasoning arrives as reasoning deltas,
    // then one answer, with no first draft and no stray close tag.
    let (mut reasoning, mut content) = (String::new(), String::new());
    for data in fixture("omlx/chat-stream-thinking-budget-64.sse")
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .filter(|data| *data != "[DONE]")
    {
        let chunk: serde_json::Value = serde_json::from_str(data).unwrap();
        for choice in chunk["choices"].as_array().into_iter().flatten() {
            let delta = &choice["delta"];
            reasoning.push_str(delta["reasoning_content"].as_str().unwrap_or_default());
            content.push_str(delta["content"].as_str().unwrap_or_default());
        }
    }
    assert!(!reasoning.is_empty() && reasoning.len() * 3 < long.len());
    assert_eq!(content.matches("25 sheep").count(), 1, "{content}");
    assert!(!content.contains("26") && !content.contains("</think>"));
    assert!(content.contains("25"));
}

#[tokio::test]
async fn ollama() {
    let key = SecretString::from("k");
    let base = serve(
        vec![
            ("/v1/models", fixture("ollama/models.json")),
            ("/api/ps", fixture("ollama/api-ps.json")),
            ("/api/show", fixture("ollama/api-show.json")),
        ],
        "",
    )
    .await;
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            &base,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::Ollama
    );
    let limits = read_engine_limits(BackendProtocol::OpenAi, &base, &key, "qwen3-coder:30b")
        .await
        .expect("a loaded model reports its num_ctx");
    assert_eq!(limits.window, Some(engine_window(32_768)));
    assert_eq!(
        limits.training_max,
        Some(262_144),
        "the GGUF's context_length from /api/show, beside the window"
    );
    assert_eq!(
        count_request_tokens(BackendProtocol::OpenAi, &base, &key, &serde_json::json!({})).await,
        None,
        "Ollama counts nothing"
    );
    // The llama-server error arrives as a string inside Ollama's own (live,
    // #220: `ornith-1.5:35b` at its 32,768-token window).
    assert!(matches!(
        http_error(400, "ollama/error-overflow.json"),
        ModelError::ContextOverflow {
            window: Some(32_768)
        }
    ));
    assert!(matches!(
        http_error(500, "ollama/error-oom.json"),
        ModelError::ServerOutOfMemory { .. }
    ));
}

/// Ollama's `/api/show` is read beside `/api/ps` and `/api/version` (it does
/// not load the model), and what it publishes about thinking is kept per model
/// whether or not the model is loaded: a model `/api/ps` does not list has no
/// window but has its controls. A body with neither a `thinking` object nor the
/// `thinking` capability leaves everything unknown; one with only the
/// capability has the off switch alone.
#[tokio::test]
async fn ollama_keeps_the_thinking_controls_its_show_publishes() {
    use crate::engine::{effort_levels_of, profile_for, EffortLevels};
    let key = SecretString::from("k");
    let proto = BackendProtocol::OpenAi;
    for (show, off, effort_levels) in [
        (
            "ollama/api-show-thinking-boolean.json",
            true,
            EffortLevels::Unsupported,
        ),
        (
            "ollama/api-show-thinking-levels.json",
            false,
            EffortLevels::Levels(vec!["low", "medium", "high"]),
        ),
        (
            "ollama/api-show-thinking-unsupported.json",
            false,
            EffortLevels::Unsupported,
        ),
        // The capability list names `thinking` and there is no object: the
        // off switch, and no published level (nothing declared, so none).
        (
            "ollama/api-show-thinking-capability-only.json",
            true,
            EffortLevels::Unknown,
        ),
        ("ollama/api-show.json", false, EffortLevels::Unknown),
    ] {
        let base = serve(
            vec![
                ("/v1/models", fixture("ollama/models.json")),
                ("/api/ps", fixture("ollama/api-ps.json")),
                ("/api/show", fixture(show)),
                ("/api/version", fixture("ollama/api-version.json")),
            ],
            "",
        )
        .await;
        assert_eq!(
            ensure_detected(proto, &base, &key, EngineChoice::Auto, false).await,
            Engine::Ollama
        );
        // The loaded model has its window and its controls; one `/api/ps`
        // does not list has no window and the same controls.
        let loaded = read_engine_limits(proto, &base, &key, "qwen3-coder:30b").await;
        assert_eq!(
            loaded.and_then(|limits| limits.window),
            Some(engine_window(32_768)),
            "{show}"
        );
        assert_eq!(
            read_engine_limits(proto, &base, &key, "not-loaded:7b").await,
            None,
            "{show}: not loaded"
        );
        for model in ["qwen3-coder:30b", "not-loaded:7b"] {
            let thinking = profile_for(proto, &base, Engine::Ollama, model).thinking;
            assert_eq!(thinking.has_off_switch(), off, "{show} {model}");
            assert_eq!(thinking.token_limit, model::Fact::Unknown, "{show} {model}");
            assert_eq!(
                effort_levels_of(proto, &base, model, Some(Engine::Ollama), &[]),
                effort_levels,
                "{show} {model}"
            );
        }
    }
}

/// A body that lists the `thinking` capability and has no `thinking` object
/// is a signal only from an Ollama that has the field (v0.34.3 and later):
/// before it no model has one, and gpt-oss, which cannot be disabled, lists
/// the capability too. An older version, one that does not answer, and one
/// that answers nonsense give no off switch; the version that does is read
/// from `/api/version` beside `/api/show`.
#[tokio::test]
async fn ollama_reads_a_missing_thinking_object_by_the_servers_version() {
    use crate::engine::profile_for;
    let key = SecretString::from("k");
    let proto = BackendProtocol::OpenAi;
    let version = |text: &str| format!(r#"{{"version":"{text}"}}"#);
    let silent = r#"{"version":null}"#.to_string();
    for (version_answer, off) in [
        (Some(version("0.40.18")), true),
        (Some(version("0.34.3")), true),
        (Some(version("0.34.3-rc0")), true),
        (Some(version("0.34.2")), false),
        (Some(version("0.33.9")), false),
        (Some(silent), false),
        (Some(version("dev")), false),
        // `/api/version` unreachable: the route is not served (404).
        (None, false),
    ] {
        let mut routes = vec![
            ("/v1/models", fixture("ollama/models.json")),
            ("/api/ps", fixture("ollama/api-ps.json")),
            (
                "/api/show",
                fixture("ollama/api-show-thinking-capability-only.json"),
            ),
        ];
        routes.extend(
            version_answer
                .clone()
                .map(|answer| ("/api/version", answer)),
        );
        let base = serve(routes, "").await;
        assert_eq!(
            ensure_detected(proto, &base, &key, EngineChoice::Auto, false).await,
            Engine::Ollama
        );
        read_engine_limits(proto, &base, &key, "qwen3-coder:30b").await;
        assert_eq!(
            profile_for(proto, &base, Engine::Ollama, "qwen3-coder:30b")
                .thinking
                .has_off_switch(),
            off,
            "{version_answer:?}"
        );
    }
}

#[tokio::test]
async fn lm_studio() {
    let key = SecretString::from("k");
    let base = serve(
        vec![
            ("/v1/models", fixture("lmstudio/models.json")),
            ("/api/v1/models", fixture("lmstudio/api-v1-models.json")),
        ],
        "",
    )
    .await;
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            &base,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::LmStudio
    );
    let limits = read_engine_limits(
        BackendProtocol::OpenAi,
        &base,
        &key,
        "google/gemma-4-26b-a4b",
    )
    .await
    .expect("a loaded model reports its length");
    assert_eq!(
        limits.window,
        Some(engine_window(4_096)),
        "not the 262k training maximum"
    );
    assert_eq!(limits.training_max, Some(262_144), "carried beside it");
    // LM Studio's overflow is an error event inside a 200 stream.
    let event = fixture("lmstudio/error-overflow.txt");
    let data = event
        .lines()
        .find_map(|line| line.strip_prefix("data: "))
        .expect("an SSE data line");
    let event: serde_json::Value = serde_json::from_str(data).expect("the event is JSON");
    assert!(matches!(
        crate::http::classify_sse_error_event(&event),
        ModelError::ContextOverflow {
            window: Some(30_000)
        }
    ));
}

#[tokio::test]
async fn llama_cpp() {
    let key = SecretString::from("k");
    let base = serve(
        vec![
            ("/v1/models", fixture("llamacpp/models-ctx-8192.json")),
            // Router mode: only `?model=` names the slot; a bare `/props`
            // reads 0. The bodies are a single-model launch with `-c 8192`
            // (below the model's 262,144) served as a router would; router
            // mode itself was not run live (#221).
            (
                "/props?model=ornith-1.5-35b",
                fixture("llamacpp/props-ctx-8192.json"),
            ),
            (
                "/props",
                r#"{"default_generation_settings":{"n_ctx":0},"total_slots":4}"#.to_string(),
            ),
            (
                "/v1/chat/completions/input_tokens",
                fixture("llamacpp/count.json"),
            ),
            (
                "/v1/messages/count_tokens",
                fixture("llamacpp/count-anthropic.json"),
            ),
        ],
        "llama.cpp",
    )
    .await;
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            &base,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::LlamaCpp
    );
    let limits = read_engine_limits(BackendProtocol::OpenAi, &base, &key, "ornith-1.5-35b")
        .await
        .expect("a slot reports its n_ctx");
    assert_eq!(limits.window, Some(engine_window(8_192)), "not n_ctx_train");
    assert_eq!(limits.training_max, Some(262_144), "n_ctx_train, beside it");
    assert_eq!(
        crate::context_window::cached_limits(BackendProtocol::OpenAi, &base, "ornith-1.5-35b")
            .and_then(|cached| cached.window),
        Some(engine_window(8_192)),
        "remembered for the endpoint and model"
    );
    assert_eq!(
        count_request_tokens(BackendProtocol::OpenAi, &base, &key, &serde_json::json!({})).await,
        Some(13)
    );
    // The Anthropic path counts too, once that provider has seen the engine.
    assert_eq!(
        ensure_detected(
            BackendProtocol::Anthropic,
            &base,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::LlamaCpp
    );
    assert_eq!(
        count_request_tokens(
            BackendProtocol::Anthropic,
            &base,
            &key,
            &serde_json::json!({})
        )
        .await,
        Some(13)
    );
    assert!(matches!(
        http_error(400, "llamacpp/error-overflow.json"),
        ModelError::ContextOverflow {
            window: Some(262_144)
        }
    ));
    assert!(matches!(
        http_error(400, "llamacpp/error-overflow-anthropic.json"),
        ModelError::ContextOverflow {
            window: Some(262_144)
        }
    ));
    assert!(matches!(
        http_error(500, "llamacpp/error-oom.json"),
        ModelError::ServerOutOfMemory { .. }
    ));
}

#[tokio::test]
async fn mlx_lm() {
    let key = SecretString::from("k");
    let base = serve(
        vec![("/v1/models", fixture("mlx-lm/models.json"))],
        "BaseHTTP/0.6 Python/3.14.8",
    )
    .await;
    let model =
        "/Users/camilo/.omlx/models/mlx-community/NVIDIA-Nemotron-3.5-Lightning-30B-A3B-4bit";
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            &base,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::MlxLm
    );
    assert_eq!(
        read_engine_limits(BackendProtocol::OpenAi, &base, &key, model).await,
        None,
        "mlx_lm enforces no window: nothing to read"
    );
    // A dead generation thread is a plain failure, not a memory one: the
    // research could not tie it to memory, so it is shown as it is.
    assert!(matches!(
        http_error(404, "mlx-lm/error-generation-dead.json"),
        ModelError::Http { status: 404, .. }
    ));
    // Its own errors are a bare string (live, #226): a refused request or a plain
    // failure with the server's words, never read as a window or memory refusal.
    for (status, path, words, refused) in [
        (
            411,
            "mlx-lm/error-411.json",
            "Content-Length header is required",
            false,
        ),
        (
            400,
            "mlx-lm/error-bad-json.json",
            "Invalid JSON in request body",
            true,
        ),
        (
            400,
            "mlx-lm/error-not-dict.json",
            "should be a JSON dictionary",
            true,
        ),
    ] {
        match (http_error(status, path), refused) {
            (
                ModelError::InvalidRequest {
                    status: got, body, ..
                },
                true,
            )
            | (
                ModelError::Http {
                    status: got, body, ..
                },
                false,
            ) => {
                assert_eq!(got, status, "{path}");
                assert!(body.contains(words), "{path}: {body}");
            }
            (other, _) => panic!("{path}: {other:?}"),
        }
    }
}
