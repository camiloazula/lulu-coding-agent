//! Tier 2 adapters against loopback servers replaying each engine's recorded
//! answers: `vLLM`, `SGLang`, Splash, the two official clouds and `OpenRouter` are
//! detected, their limits read with the source each deserves, their count
//! endpoints used where they have one, and their errors classified. A server
//! shaped like an engine with no adapter is generic, and read generically.

use std::sync::{Arc, Mutex};

use futures::StreamExt;
use model::{BackendProtocol, Engine, EngineChoice, Limit, LimitSource, Model, ModelError};
use secrecy::SecretString;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::tier1_tests::{engine_window, fixture, http_error};
use crate::engine::{count_request_tokens, ensure_detected, read_engine_limits, remember_engine};

/// Every request a server received: its head and its body.
pub(super) type Requests = Arc<Mutex<Vec<String>>>;

/// A loopback server answering each route (a full path with its query
/// first, then the bare path) with its body, 404 otherwise; every answer
/// carries `headers`. Each request it reads is recorded.
pub(super) async fn serve(
    routes: Vec<(&'static str, String)>,
    headers: &'static str,
) -> (String, Requests) {
    let routes = routes
        .into_iter()
        .map(|(route, body)| (route, 200, body))
        .collect();
    serve_with_status(routes, headers).await
}

/// [`serve`], with each route's status.
pub(super) async fn serve_with_status(
    routes: Vec<(&'static str, u16, String)>,
    headers: &'static str,
) -> (String, Requests) {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind the engine server");
    let addr = listener.local_addr().expect("listener addr");
    let requests: Requests = Arc::default();
    let seen = Arc::clone(&requests);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let request = read_request(&mut socket).await;
            let full = request.split_whitespace().nth(1).unwrap_or("/").to_string();
            let bare = full.split('?').next().unwrap_or("/").to_string();
            if let Ok(mut seen) = seen.lock() {
                seen.push(request);
            }
            let (status, body) = routes
                .iter()
                .find(|(route, _, _)| *route == full)
                .or_else(|| routes.iter().find(|(route, _, _)| *route == bare))
                .map_or((404, String::new()), |(_, status, body)| {
                    (*status, body.clone())
                });
            let kind = if body.starts_with("data:") {
                "text/event-stream"
            } else {
                "application/json"
            };
            let response = format!(
                "HTTP/1.1 {status} X\r\n{headers}content-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    (format!("http://{addr}"), requests)
}

/// One request, read whole: its head, then as much body as it names.
async fn read_request(socket: &mut tokio::net::TcpStream) -> String {
    let mut request = Vec::new();
    let mut buf = vec![0_u8; 16 * 1024];
    loop {
        let n = socket.read(&mut buf).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        request.extend_from_slice(&buf[..n]);
        let text = String::from_utf8_lossy(&request).to_string();
        let Some(head_end) = text.find("\r\n\r\n") else {
            continue;
        };
        let length = text[..head_end]
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        if request.len() >= head_end + 4 + length {
            break;
        }
    }
    String::from_utf8_lossy(&request).to_string()
}

/// The JSON body of the recorded request to `path`.
fn body_sent_to(requests: &Requests, path: &str) -> serde_json::Value {
    let requests = requests.lock().expect("requests");
    let request = requests
        .iter()
        .find(|request| request.split_whitespace().nth(1) == Some(path))
        .unwrap_or_else(|| panic!("no request to {path}"));
    let body = request.split_once("\r\n\r\n").map_or("", |(_, body)| body);
    serde_json::from_str(body).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn limit(tokens: usize, source: LimitSource) -> Limit {
    Limit::new(tokens, source)
}

/// A request the way a provider sends it, with the fields that shape only
/// the reply.
fn chat_request() -> serde_json::Value {
    serde_json::json!({
        "model": "m",
        "messages": [{ "role": "user", "content": "hi" }],
        "stream": true,
        "max_tokens": 4_096,
        "temperature": 0.2
    })
}

#[tokio::test]
async fn vllm() {
    let key = SecretString::from("k");
    let (root, requests) = serve(
        vec![
            ("/v1/models", fixture("vllm/models.json")),
            ("/tokenize", fixture("vllm/tokenize.json")),
            (
                "/v1/messages/count_tokens",
                fixture("vllm/count-anthropic.json"),
            ),
        ],
        "server: uvicorn\r\n",
    )
    .await;
    let base = format!("{root}/v1");
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            &base,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::Vllm
    );
    let limits = read_engine_limits(
        BackendProtocol::OpenAi,
        &base,
        &key,
        "RedHatAI/Qwen3.8-27B-INT4",
    )
    .await
    .expect("vLLM lists its window");
    assert_eq!(limits.window, Some(engine_window(32_768)));
    // The chat form of `/tokenize`, with the reply's fields left out.
    assert_eq!(
        count_request_tokens(BackendProtocol::OpenAi, &base, &key, &chat_request()).await,
        Some(55)
    );
    let sent = body_sent_to(&requests, "/tokenize");
    assert!(sent.get("messages").is_some(), "{sent}");
    for field in ["stream", "max_tokens", "temperature"] {
        assert!(sent.get(field).is_none(), "{field} sent to a count: {sent}");
    }
    // The Anthropic route counts too.
    assert_eq!(
        ensure_detected(
            BackendProtocol::Anthropic,
            &root,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::Vllm
    );
    assert!(
        count_request_tokens(BackendProtocol::Anthropic, &root, &key, &chat_request())
            .await
            .is_some()
    );
    assert!(matches!(
        http_error(400, "vllm/error-overflow.json"),
        ModelError::ContextOverflow {
            window: Some(32_768)
        }
    ));
    assert!(matches!(
        http_error(400, "vllm/error-overflow-anthropic.json"),
        ModelError::ContextOverflow {
            window: Some(32_768)
        }
    ));
    // A reply asked for beyond the window is the request's fault, not the
    // conversation's: compacting would not help.
    assert!(matches!(
        http_error(400, "vllm/error-overflow-max-tokens.json"),
        ModelError::InvalidRequest { status: 400, .. }
    ));
    // A prompt that fills the window exactly, with no `max_tokens`, is
    // refused for having no room to reply, not for its size.
    assert!(matches!(
        http_error(400, "vllm/error-no-room.json"),
        ModelError::InvalidRequest { status: 400, .. }
    ));
    // A model's chat template names the effort levels it takes: a level it
    // does not list is the request's fault, not the conversation's.
    for fixture in [
        "vllm/error-effort-unlisted.json",
        "vllm/error-effort-invalid.json",
    ] {
        assert!(matches!(
            http_error(400, fixture),
            ModelError::InvalidRequest { status: 400, .. }
        ));
    }
    // A dead engine and a full queue are plain failures, not memory ones.
    assert!(matches!(
        http_error(500, "vllm/error-oom.json"),
        ModelError::Http { status: 500, .. }
    ));
    assert!(matches!(
        http_error(503, "vllm/error-busy.json"),
        ModelError::Http { status: 503, .. }
    ));
}

/// Splash (documented from its source, `docs/design/engines/splash.md`): its
/// model list names it on both protocols whatever `Server` header it sends,
/// the window is the served id's or the alias's `max_model_len`, each protocol
/// has a count endpoint, and a prompt over the window or the server's memory
/// is a context overflow with no window to learn.
#[tokio::test]
async fn splash() {
    let key = SecretString::from("k");
    let (root, requests) = serve(
        vec![
            ("/v1/models", fixture("splash/models.json")),
            (
                "/v1/chat/completions/count_tokens",
                fixture("splash/count.json"),
            ),
            (
                "/v1/messages/count_tokens",
                fixture("splash/count-anthropic.json"),
            ),
        ],
        "server: Splash\r\n",
    )
    .await;
    let base = format!("{root}/v1");
    for (protocol, endpoint) in [
        (BackendProtocol::OpenAi, base.as_str()),
        (BackendProtocol::Anthropic, root.as_str()),
    ] {
        assert_eq!(
            ensure_detected(protocol, endpoint, &key, EngineChoice::Auto, false).await,
            Engine::Splash,
            "{protocol:?}"
        );
        for id in ["unsloth/Qwen4-35B-A3B-GGUF:UD-Q4_K_M", "qwen"] {
            let limits = read_engine_limits(protocol, endpoint, &key, id)
                .await
                .expect("Splash lists its window");
            assert_eq!(limits.window, Some(engine_window(1_048_576)), "{id}");
            // The same reading keeps the model's `reasoning.efforts`, under
            // the protocol the provider speaks.
            assert_eq!(
                crate::engine::listed_effort_levels(protocol, endpoint, id),
                Some(vec!["low", "high", "xhigh"]),
                "{protocol:?} {id}"
            );
            // Splash reads the level over both APIs (beside the thinking cap
            // over Messages), so the list is what the model is offered.
            assert_eq!(
                crate::engine::effort_levels_of(protocol, endpoint, id, Some(Engine::Splash), &[]),
                crate::engine::EffortLevels::Levels(vec!["low", "high", "xhigh"]),
                "{protocol:?} {id}"
            );
        }
    }
    // Chat Completions counts at its own path, Messages at `/v1/messages/count_tokens`,
    // each with the reply's fields left out.
    // The two counts differ by one on the live check ("hello there": 24 over
    // Chat Completions, 25 over Messages).
    for (protocol, endpoint, path, counted) in [
        (
            BackendProtocol::OpenAi,
            base.as_str(),
            "/v1/chat/completions/count_tokens",
            24,
        ),
        (
            BackendProtocol::Anthropic,
            root.as_str(),
            "/v1/messages/count_tokens",
            25,
        ),
    ] {
        assert_eq!(
            count_request_tokens(protocol, endpoint, &key, &chat_request()).await,
            Some(counted),
            "{protocol:?}"
        );
        let sent = body_sent_to(&requests, path);
        assert!(sent.get("messages").is_some(), "{sent}");
        for field in ["stream", "max_tokens", "temperature"] {
            assert!(sent.get(field).is_none(), "{field} sent to a count: {sent}");
        }
    }
    // Over the window and over what memory holds are the same refusal, on both
    // protocols: compact and retry. Neither names a window worth learning:
    // the overflow's second number is one below the window, the capacity's
    // is what memory holds now.
    for fixture in [
        "splash/error-overflow.json",
        "splash/error-overflow-anthropic.json",
        "splash/error-capacity.json",
        "splash/error-capacity-anthropic.json",
    ] {
        assert!(
            matches!(
                http_error(400, fixture),
                ModelError::ContextOverflow { window: None }
            ),
            "{fixture}"
        );
    }
    // A full queue is a plain, retried failure on both protocols (`server_error`
    // over Chat Completions, `overloaded_error` over Messages).
    for fixture in ["splash/error-busy.json", "splash/error-busy-anthropic.json"] {
        assert!(
            matches!(
                http_error(503, fixture),
                ModelError::Http { status: 503, .. }
            ),
            "{fixture}"
        );
    }
}

#[tokio::test]
async fn sglang() {
    let key = SecretString::from("k");
    let (root, requests) = serve(
        vec![
            ("/v1/models", fixture("sglang/models.json")),
            ("/server_info", fixture("sglang/server-info.json")),
            ("/tokenize", fixture("sglang/tokenize.json")),
        ],
        "server: uvicorn\r\n",
    )
    .await;
    let base = format!("{root}/v1");
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            &base,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::Sglang
    );
    // Live fixtures (#224): the model is served under its launch path.
    let limits = read_engine_limits(
        BackendProtocol::OpenAi,
        &base,
        &key,
        "/Users/camilo/Development/sglang/overlays/ornith35-text",
    )
    .await
    .expect("SGLang lists its window");
    assert_eq!(limits.window, Some(engine_window(32_768)));
    assert_eq!(
        limits.input,
        Some(limit(32_762, LimitSource::Engine)),
        "the scheduler's bound, below the window"
    );
    assert_eq!(
        count_request_tokens(BackendProtocol::OpenAi, &base, &key, &chat_request()).await,
        Some(13),
        "the template's count, not the tokenizer's max_model_len"
    );
    assert!(body_sent_to(&requests, "/tokenize").get("stream").is_none());
    assert!(matches!(
        http_error(400, "sglang/error-overflow.json"),
        ModelError::ContextOverflow {
            window: Some(32_768)
        }
    ));
    assert!(matches!(
        http_error(400, "sglang/error-overflow-prompt.json"),
        ModelError::ContextOverflow {
            window: Some(32_768)
        }
    ));
    assert!(matches!(
        http_error(400, "sglang/error-overflow-anthropic.json"),
        ModelError::ContextOverflow { .. }
    ));
    // The scheduler's bound arrives inside a 200 stream.
    let event = fixture("sglang/error-overflow-scheduler.sse");
    let data = event
        .lines()
        .find_map(|line| line.strip_prefix("data: "))
        .expect("an SSE data line");
    assert!(matches!(
        crate::http::classify_sse_error_event(&serde_json::from_str(data).expect("JSON")),
        ModelError::ContextOverflow { .. }
    ));
    assert!(matches!(
        http_error(500, "sglang/error-oom.json"),
        ModelError::ServerOutOfMemory { .. }
    ));
    assert!(matches!(
        http_error(503, "sglang/error-busy.json"),
        ModelError::Http { status: 503, .. }
    ));
}

/// The official Anthropic cloud: its model list names each model's window
/// and output cap, which replace the published table; a model on a later
/// page is found by the list's cursor; the count endpoint gets the
/// Anthropic headers and no reply fields.
#[tokio::test]
async fn anthropic_cloud() {
    let key = SecretString::from("k");
    let second_page = serde_json::json!({
        "data": [{ "id": "claude-sonnet-4-5", "type": "model", "max_input_tokens": 200_000, "max_tokens": 64_000 }],
        "has_more": false
    })
    .to_string();
    let (base, requests) = serve(
        vec![
            (
                "/v1/models?limit=1000&after_id=claude-haiku-4-5-20251001",
                second_page,
            ),
            ("/v1/models", fixture("anthropic/models.json")),
            ("/v1/messages/count_tokens", fixture("anthropic/count.json")),
        ],
        "",
    )
    .await;
    assert_eq!(
        ensure_detected(
            BackendProtocol::Anthropic,
            &base,
            &key,
            EngineChoice::Auto,
            true
        )
        .await,
        Engine::Anthropic
    );
    read_engine_limits(BackendProtocol::Anthropic, &base, &key, "claude-opus-5-5")
        .await
        .expect("listed on the first page");
    let model = crate::AnthropicProvider::with_base_url_and_official_cloud(&base, "k", true)
        .model("claude-opus-5-5");
    let limits = model.limits();
    assert_eq!(
        limits.window,
        Some(limit(1_000_000, LimitSource::Engine)),
        "the API's window, not the table's 200k"
    );
    assert_eq!(limits.output_cap, Some(limit(128_000, LimitSource::Engine)));
    let sonnet = read_engine_limits(BackendProtocol::Anthropic, &base, &key, "claude-sonnet-4-5")
        .await
        .expect("listed on the second page");
    assert_eq!(sonnet.output_cap, Some(limit(64_000, LimitSource::Engine)));
    // An unlisted model is looked for to the list's end, then keeps the
    // table.
    assert_eq!(
        read_engine_limits(BackendProtocol::Anthropic, &base, &key, "claude-unlisted").await,
        None
    );
    let unlisted = crate::AnthropicProvider::with_base_url_and_official_cloud(&base, "k", true)
        .model("claude-unlisted");
    assert_eq!(
        unlisted.limits().window,
        Some(limit(200_000, LimitSource::CloudFacts))
    );
    assert_eq!(
        count_request_tokens(BackendProtocol::Anthropic, &base, &key, &chat_request()).await,
        Some(2_095)
    );
    let sent = body_sent_to(&requests, "/v1/messages/count_tokens");
    assert!(sent.get("max_tokens").is_none() && sent.get("stream").is_none());
    let head = requests.lock().expect("requests").join("\n").to_lowercase();
    assert!(head.contains("x-api-key: k"), "{head}");
    assert!(head.contains("anthropic-version: 2023-06-01"), "{head}");
    assert!(!head.contains("authorization:"), "{head}");
    assert!(matches!(
        http_error(400, "anthropic/error-overflow.json"),
        ModelError::ContextOverflow { .. }
    ));
}

/// The official `OpenAI` cloud names no limits in its API: the facts table,
/// moved into `engine::cloud`, still gives them, and nothing is read.
#[tokio::test]
async fn openai_cloud() {
    let key = SecretString::from("k");
    // Nothing listens here: a read would fail.
    let base = "http://127.0.0.1:9/openai-cloud/v1";
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            base,
            &key,
            EngineChoice::Auto,
            true
        )
        .await,
        Engine::OpenAi
    );
    assert_eq!(
        read_engine_limits(BackendProtocol::OpenAi, base, &key, "gpt-4o").await,
        None
    );
    assert_eq!(
        count_request_tokens(BackendProtocol::OpenAi, base, &key, &chat_request()).await,
        None,
        "its count endpoint takes the Responses shape only"
    );
    let model =
        crate::OpenAIProvider::with_base_url_and_official_cloud(base, "k", true).model("gpt-4o");
    assert_eq!(
        model.limits().window,
        Some(limit(128_000, LimitSource::CloudFacts))
    );
    assert!(matches!(
        http_error(400, "openai/error-overflow.json"),
        ModelError::ContextOverflow { .. }
    ));
}

/// `OpenRouter`: its catalog's window is only advertised; the routed
/// endpoints' smallest window is the one that applies; its typed overflow
/// is read from `metadata.error_type`; and every request turns its silent
/// compression off.
#[tokio::test]
async fn openrouter() {
    let key = SecretString::from("k");
    let (root, _) = serve(
        vec![
            ("/api/v1/models", fixture("openrouter/models.json")),
            (
                "/api/v1/models/openai/gpt-4/endpoints",
                fixture("openrouter/endpoints.json"),
            ),
        ],
        "",
    )
    .await;
    let base = format!("{root}/api/v1");
    // A session reads the model list before it knows the engine, as the
    // generic reading: every catalog window is taken as enforced.
    let infos = crate::OpenAIProvider::with_base_url(&base, "k")
        .list_model_infos()
        .await
        .expect("the catalog");
    let cached = |id: &str| {
        crate::context_window::cached_limits(BackendProtocol::OpenAi, &base, id)
            .and_then(|limits| limits.window)
    };
    assert!(infos
        .iter()
        .filter_map(|info| info.context_window.map(|window| (info, window)))
        .all(|(info, window)| cached(&info.id) == Some(window)));
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            &base,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::OpenRouter
    );
    // Once the engine is known, every catalog window is only advertised,
    // read or not by the adapter.
    let listed: Vec<_> = infos
        .iter()
        .filter_map(|info| info.context_window.map(|window| (info.id.clone(), window)))
        .collect();
    assert!(!listed.is_empty(), "the catalog names windows");
    for (id, window) in &listed {
        assert_eq!(
            cached(id),
            Some(Limit::new(window.tokens, LimitSource::Advertised)),
            "{id}"
        );
    }
    // Later lists keep the label.
    crate::OpenAIProvider::with_base_url(&base, "k")
        .list_model_infos()
        .await
        .expect("the catalog");
    let (id, window) = &listed[0];
    assert_eq!(
        cached(id),
        Some(Limit::new(window.tokens, LimitSource::Advertised))
    );
    let limits = read_engine_limits(BackendProtocol::OpenAi, &base, &key, "openai/gpt-4")
        .await
        .expect("the endpoints list");
    assert_eq!(limits.window, Some(engine_window(8_192)));
    assert_eq!(limits.output_cap, Some(limit(4_096, LimitSource::Engine)));
    assert!(matches!(
        http_error(400, "openrouter/error-overflow.json"),
        ModelError::ContextOverflow { .. }
    ));
    let typed_only = r#"{"error":{"code":400,"message":"Provider returned error","metadata":{"error_type":"context_length_exceeded"}}}"#;
    assert!(matches!(
        crate::http::classify_http_error(400, &reqwest::header::HeaderMap::new(), typed_only),
        ModelError::ContextOverflow { .. }
    ));
    assert!(!matches!(
        http_error(529, "openrouter/error-messages-skin.json"),
        ModelError::ContextOverflow { .. }
    ));

    // The compression opt-out on a chat request to an OpenRouter endpoint.
    let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
    let (chat_base, body) = crate::http::serve_sse_once_capturing_request(sse).await;
    remember_engine(BackendProtocol::OpenAi, &chat_base, Engine::OpenRouter);
    let request = model::CompletionRequest {
        messages: vec![model::Message::user("hi")],
        tools: Vec::new(),
        reasoning: None,
        max_tokens: Some(64),
        tool_choice: model::ToolChoice::Auto,
    };
    let _: Vec<_> = crate::OpenAIProvider::with_base_url(&chat_base, "k")
        .model("openai/gpt-4")
        .stream(request)
        .collect()
        .await;
    let sent: serde_json::Value =
        serde_json::from_str(&body.await.expect("the chat request")).expect("JSON");
    assert_eq!(
        sent["plugins"],
        serde_json::json!([{ "id": "context-compression", "enabled": false }])
    );
}

/// A gateway's listed windows are only advertised: the generic reading's
/// claim that they are enforced is relabelled once the engine is known (a
/// gateway named in config too), but a window an overflow measured is kept.
#[tokio::test]
async fn a_gateways_listed_window_is_relabelled_but_a_measured_one_is_kept() {
    let key = SecretString::from("k");
    let routes = || vec![("/api/v1/models", fixture("openrouter/models.json"))];
    let cached = |base: &str| {
        crate::context_window::cached_limits(BackendProtocol::OpenAi, base, "openai/gpt-4")
            .and_then(|limits| limits.window)
    };
    // The generic reading gets there first, as in a session, and calls the
    // listed number the engine's.
    let (root, _) = serve(routes(), "").await;
    let base = format!("{root}/api/v1");
    crate::OpenAIProvider::with_base_url(&base, "k")
        .list_model_infos()
        .await
        .expect("the catalog");
    assert_eq!(cached(&base), Some(engine_window(8_192)));
    // An overflow then measures the routed endpoint at 4k.
    crate::engine::generic::learn_from_error(
        BackendProtocol::OpenAi,
        &base,
        "openai/gpt-4",
        &ModelError::ContextOverflow {
            window: Some(4_096),
        },
    );
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            &base,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::OpenRouter
    );
    assert_eq!(
        cached(&base),
        Some(engine_window(4_096)),
        "a measured window is not relabelled as advertised"
    );
    // A gateway named in config, with no detection, is relabelled too.
    let (named, _) = serve(routes(), "").await;
    let named = format!("{named}/api/v1");
    crate::OpenAIProvider::with_base_url(&named, "k")
        .list_model_infos()
        .await
        .expect("the catalog");
    assert_eq!(cached(&named), Some(engine_window(8_192)));
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            &named,
            &key,
            EngineChoice::Named(Engine::OpenRouter),
            false
        )
        .await,
        Engine::OpenRouter
    );
    assert_eq!(
        cached(&named),
        Some(limit(8_192, LimitSource::Advertised)),
        "relabelled once the engine is known"
    );
}

/// Servers shaped like engines lulu has no adapter for (TGI, `KoboldCpp`,
/// `LocalAI`, Jan, `LiteLLM`) are `Generic`: none is named, no adapter reads
/// them, nothing is counted for them, and the generic path still reads the
/// window where the server names one (a single-model `/info`, llama.cpp's
/// `/props` behind a window-less `/api/tags`, a list's `max_input_tokens`).
#[tokio::test]
async fn servers_without_an_adapter_are_generic_and_read_generically() {
    let key = SecretString::from("k");
    let models = |path: &str| ("/v1/models", fixture(path));
    for (name, routes, headers, model, window) in [
        (
            "tgi",
            vec![
                models("generic/tgi-models.json"),
                ("/info", fixture("generic/tgi-info.json")),
            ],
            "",
            "Qwen/Qwen2.5-Coder-7B-Instruct",
            Some(engine_window(32_768)),
        ),
        (
            "koboldcpp",
            vec![
                models("generic/koboldcpp-models.json"),
                ("/api/tags", fixture("generic/koboldcpp-api-tags.json")),
                ("/props", fixture("generic/koboldcpp-props.json")),
            ],
            "",
            "koboldcpp/Nemotron-3.5-Lightning-30B-A3B-Q4_K_M",
            Some(engine_window(32_768)),
        ),
        (
            "jan",
            vec![models("generic/jan-models.json")],
            "",
            "janhq/Jan-code-4b-gguf",
            None,
        ),
        (
            "localai",
            vec![
                models("generic/localai-models.json"),
                (
                    "/.well-known/localai.json",
                    fixture("generic/localai-well-known.json"),
                ),
                ("/", fixture("ollama/root.txt")),
            ],
            "",
            "qwen3-coder-30b",
            None,
        ),
        (
            "litellm",
            vec![models("generic/litellm-models.json")],
            "x-litellm-version: 1.103.2\r\n",
            "qwen3-coder",
            Some(engine_window(32_768)),
        ),
    ] {
        let (root, _) = serve(routes, headers).await;
        let base = format!("{root}/v1");
        assert_eq!(
            ensure_detected(
                BackendProtocol::OpenAi,
                &base,
                &key,
                EngineChoice::Auto,
                false
            )
            .await,
            Engine::Generic,
            "{name}"
        );
        assert_eq!(
            read_engine_limits(BackendProtocol::OpenAi, &base, &key, model).await,
            None,
            "{name} has no adapter"
        );
        assert_eq!(
            count_request_tokens(BackendProtocol::OpenAi, &base, &key, &chat_request()).await,
            None,
            "{name}: nothing is counted for a generic server"
        );
        let infos = crate::OpenAIProvider::with_base_url(&base, "k")
            .list_model_infos()
            .await
            .expect("the list");
        assert_eq!(
            infos
                .iter()
                .find(|info| info.id == model)
                .and_then(|info| info.context_window),
            window,
            "{name}"
        );
    }
}

/// `LiteLLM`'s Anthropic-shaped model list is read generically too: its
/// `max_input_tokens` is the window, and the server stays generic.
#[tokio::test]
async fn an_anthropic_shaped_list_from_a_generic_server_is_read_generically() {
    let key = SecretString::from("k");
    let (root, _) = serve(
        vec![(
            "/v1/models",
            // The output cap differs from the input limit, so the window can
            // only have come from `max_input_tokens`.
            fixture("generic/litellm-models-anthropic.json")
                .replace("\"max_tokens\": 32768", "\"max_tokens\": 4096"),
        )],
        "x-litellm-version: 1.103.2\r\n",
    )
    .await;
    assert_eq!(
        ensure_detected(
            BackendProtocol::Anthropic,
            &root,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::Generic
    );
    let infos = crate::AnthropicProvider::with_base_url(&root, "k")
        .list_model_infos()
        .await
        .expect("the list");
    assert_eq!(
        infos
            .iter()
            .find(|info| info.id == "qwen3-coder")
            .and_then(|info| info.context_window),
        Some(engine_window(32_768))
    );
}

/// What a generic server's errors say is read whoever words them: a
/// gateway's own overflow class (`LiteLLM`'s) whatever the upstream's words,
/// the window a relayed error names (`LocalAI`'s), and a refusal for memory.
/// A window named by an overflow is learned for the endpoint.
#[tokio::test]
async fn a_generic_servers_errors_are_classified_and_its_window_learned() {
    for path in [
        "generic/litellm-error-overflow.json",
        "generic/litellm-error-overflow-precall.json",
        "generic/litellm-error-overflow-messages.json",
    ] {
        assert!(
            matches!(http_error(400, path), ModelError::ContextOverflow { .. }),
            "{path}"
        );
    }
    let marker_only = r#"{"error":{"message":"litellm.ContextWindowExceededError: litellm.BadRequestError: CerebrasException - Current length is 9000 while limit is 8192","type":"invalid_request_error","param":null,"code":"400"}}"#;
    assert!(matches!(
        crate::http::classify_http_error(400, &reqwest::header::HeaderMap::new(), marker_only),
        ModelError::ContextOverflow { .. }
    ));
    assert!(matches!(
        http_error(507, "generic/litellm-error-oom.json"),
        ModelError::ServerOutOfMemory { .. }
    ));
    // An overflow that names the window teaches it, where nothing listed one.
    let relayed = http_error(400, "generic/localai-error-overflow.json");
    assert!(matches!(
        relayed,
        ModelError::ContextOverflow {
            window: Some(8_192)
        }
    ));
    let endpoint = "http://127.0.0.1:9/learned-from-an-overflow/v1";
    crate::engine::generic::learn_from_error(
        BackendProtocol::OpenAi,
        endpoint,
        "relayed",
        &relayed,
    );
    assert_eq!(
        crate::context_window::cached_limits(BackendProtocol::OpenAi, endpoint, "relayed")
            .and_then(|limits| limits.window),
        Some(engine_window(8_192))
    );
}

/// A model counts a request through its engine (`Model::count_tokens`): the
/// `OpenAI` protocol through vLLM's `/tokenize`, the Anthropic one through
/// oMLX's count endpoint with the system prompt as a block, and through the
/// instrumentation every production model is wrapped in. A server with no
/// count endpoint counts nothing.
#[tokio::test]
async fn a_model_counts_through_its_engine() {
    let key = SecretString::from("k");
    let request = model::CompletionRequest {
        messages: vec![model::Message::system("sys"), model::Message::user("hi")],
        tools: Vec::new(),
        reasoning: None,
        max_tokens: Some(64),
        tool_choice: model::ToolChoice::Auto,
    };
    let (root, requests) = serve(
        vec![
            ("/v1/models", fixture("vllm/models.json")),
            ("/tokenize", fixture("vllm/tokenize.json")),
        ],
        "",
    )
    .await;
    let base = format!("{root}/v1");
    ensure_detected(
        BackendProtocol::OpenAi,
        &base,
        &key,
        EngineChoice::Auto,
        false,
    )
    .await;
    let vllm = crate::InstrumentedModel::new(
        crate::OpenAIProvider::with_base_url(&base, "k").model("RedHatAI/Qwen3.8-27B-INT4"),
    );
    assert_eq!(vllm.count_tokens(&request).await, Some(55));
    let sent = body_sent_to(&requests, "/tokenize");
    assert_eq!(sent["model"], "RedHatAI/Qwen3.8-27B-INT4");
    assert_eq!(sent["messages"][1]["content"], "hi");

    let (omlx, requests) = serve(
        vec![
            ("/v1/models", fixture("omlx/models.json")),
            ("/v1/messages/count_tokens", fixture("omlx/count.json")),
        ],
        "",
    )
    .await;
    ensure_detected(
        BackendProtocol::Anthropic,
        &omlx,
        &key,
        EngineChoice::Auto,
        false,
    )
    .await;
    let model = crate::AnthropicProvider::with_base_url(&omlx, "k")
        .model("NVIDIA-Nemotron-3.5-Lightning-30B-A3B-4bit");
    assert_eq!(model.count_tokens(&request).await, Some(288));
    let sent = body_sent_to(&requests, "/v1/messages/count_tokens");
    assert_eq!(sent["system"][0]["text"], "sys");
    assert!(sent.get("max_tokens").is_none());

    let (generic, _) = serve(
        vec![("/v1/models", r#"{"data":[{"id":"m"}]}"#.to_string())],
        "",
    )
    .await;
    let generic = format!("{generic}/v1");
    ensure_detected(
        BackendProtocol::OpenAi,
        &generic,
        &key,
        EngineChoice::Auto,
        false,
    )
    .await;
    let model = crate::OpenAIProvider::with_base_url(&generic, "k").model("m");
    assert_eq!(model.count_tokens(&request).await, None);
}
