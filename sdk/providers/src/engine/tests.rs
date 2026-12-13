//! Detecting an endpoint's engine: the list then probes, who is probed, and settling.

use super::*;

fn fixture(path: &str) -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/engines")
            .join(path),
    )
    .unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// A loopback server answering each path from `routes` (path → body), and
/// every other path with `fallback` (LM Studio answers 200 to anything).
async fn serve_routes(routes: Vec<(&'static str, String)>, fallback: (u16, String)) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind the route server");
    let addr = listener.local_addr().expect("listener addr");
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = vec![0_u8; 8 * 1024];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]).to_string();
            let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
            let (status, body) = routes
                .iter()
                .find(|(route, _)| *route == path)
                .map_or(fallback.clone(), |(_, body)| (200, body.clone()));
            let response = format!(
                "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    format!("http://{addr}/v1")
}

/// Detection over the wire: a model list that names its server settles
/// it with no probe; one that does not falls to the probes, and only an
/// answer with the engine's own shape counts, even from a server that
/// answers 200 to every path.
#[tokio::test]
async fn detection_reads_the_model_list_then_the_probes() {
    let key = SecretString::from("k");
    let omlx = serve_routes(
        vec![("/v1/models", fixture("omlx/models.json"))],
        (404, String::new()),
    )
    .await;
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            &omlx,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::Omlx
    );
    let lm_studio = serve_routes(
        vec![
            ("/v1/models", fixture("lmstudio/models.json")),
            ("/api/v1/models", fixture("lmstudio/api-v1-models.json")),
        ],
        (200, "{\"error\":\"Unexpected endpoint\"}".to_string()),
    )
    .await;
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            &lm_studio,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::LmStudio
    );
    // LocalAI has no adapter: probed first, recognised by its well-known
    // document, and left generic rather than taken for Ollama.
    let localai = serve_routes(
        vec![
            ("/v1/models", fixture("generic/localai-models.json")),
            (
                "/.well-known/localai.json",
                fixture("generic/localai-well-known.json"),
            ),
            ("/", fixture("ollama/root.txt")),
        ],
        (404, String::new()),
    )
    .await;
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            &localai,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::Generic,
        "LocalAI answers Ollama's root, and is no Ollama"
    );
    // Ollama with only namespaced models: its root text, probed last.
    let namespaced = serde_json::json!({
        "data": [{ "id": "hf.co/org/model", "object": "model", "owned_by": "org" }]
    })
    .to_string();
    let ollama = serve_routes(
        vec![
            ("/v1/models", namespaced),
            ("/", fixture("ollama/root.txt")),
        ],
        (404, String::new()),
    )
    .await;
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            &ollama,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::Ollama
    );
}

#[test]
fn probes_go_only_to_local_or_private_endpoints() {
    for url in [
        "http://localhost:8000/v1",
        "http://127.0.0.1:1234",
        "http://[::1]:8080/v1",
        "http://192.168.0.55:11434",
        "http://10.0.0.2:8000/v1",
        "http://172.20.1.3:30000",
        "http://studio.local:1234/v1",
        "http://[fd00::5]:8000/v1",
        "HTTP://LOCALHOST:8000",
    ] {
        assert!(may_probe(url), "{url}");
    }
    for url in [
        "http://[2001:db8::1]:8000/v1",
        "http://10.example.com/v1",
        "http://192.168.example.com/v1",
        "http://127.example.com/v1",
        "https://api.openai.com/v1",
        "https://openrouter.ai/api/v1",
        "http://172.32.0.1:8000",
        "https://example.com/v1",
    ] {
        assert!(!may_probe(url), "{url}");
    }
}

/// A named engine skips detection; the official cloud is its provider's
/// engine; neither sends a request.
#[tokio::test]
async fn a_named_engine_or_the_cloud_skips_detection() {
    let key = SecretString::from("k");
    // Nothing listens here: any request would fail and fall to Generic.
    let unreachable = "http://127.0.0.1:9/v1";
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            unreachable,
            &key,
            EngineChoice::Named(Engine::Vllm),
            false
        )
        .await,
        Engine::Vllm
    );
    assert_eq!(
        known_engine(BackendProtocol::OpenAi, unreachable),
        Some(Engine::Vllm)
    );
    assert_eq!(
        ensure_detected(
            BackendProtocol::Anthropic,
            "http://127.0.0.1:9",
            &key,
            EngineChoice::Auto,
            true
        )
        .await,
        Engine::Anthropic
    );
}

/// An engine named in config is used, but never reported as detected:
/// back on `auto`, the endpoint is detected again.
#[tokio::test]
async fn a_named_engine_is_not_a_detected_one() {
    let key = SecretString::from("k");
    let omlx = serve_routes(
        vec![("/v1/models", fixture("omlx/models.json"))],
        (404, String::new()),
    )
    .await;
    ensure_detected(
        BackendProtocol::OpenAi,
        &omlx,
        &key,
        EngineChoice::Named(Engine::Ollama),
        false,
    )
    .await;
    assert_eq!(
        known_engine(BackendProtocol::OpenAi, &omlx),
        Some(Engine::Ollama)
    );
    assert_eq!(detected_engine(BackendProtocol::OpenAi, &omlx), None);
    // Back on `auto`, a server that does not answer leaves no engine at
    // all, not the one named before.
    let asleep = "http://127.0.0.1:9/named-then-auto/v1";
    ensure_detected(
        BackendProtocol::OpenAi,
        asleep,
        &key,
        EngineChoice::Named(Engine::Ollama),
        false,
    )
    .await;
    ensure_detected(
        BackendProtocol::OpenAi,
        asleep,
        &key,
        EngineChoice::Auto,
        false,
    )
    .await;
    assert_eq!(known_engine(BackendProtocol::OpenAi, asleep), None);
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            &omlx,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::Omlx,
        "auto detects again"
    );
    assert_eq!(
        detected_engine(BackendProtocol::OpenAi, &omlx),
        Some(Engine::Omlx)
    );
}

/// A server that does not answer is generic for now, and not remembered:
/// it may start later, and the next model switch tries again.
#[tokio::test]
async fn an_unreachable_server_is_generic() {
    let key = SecretString::from("k");
    let endpoint = "http://127.0.0.1:9/unreachable/v1";
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            endpoint,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::Generic
    );
    assert_eq!(detected_engine(BackendProtocol::OpenAi, endpoint), None);
}

/// A server that answers its model list with a server error is not up
/// yet: generic for now, not remembered, so a later reading detects it.
#[tokio::test]
async fn a_server_error_at_detection_is_not_remembered() {
    let key = SecretString::from("k");
    let endpoint = serve_routes(Vec::new(), (503, String::new())).await;
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            &endpoint,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::Generic
    );
    assert_eq!(detected_engine(BackendProtocol::OpenAi, &endpoint), None);
}

/// What config names (or the official cloud is) is known at once; a
/// detection is kept when config leaves it to detection, a named engine
/// that config no longer names is dropped.
#[test]
fn settling_takes_what_config_says_and_keeps_a_detection() {
    let open_ai = BackendProtocol::OpenAi;
    let detected = "http://settle-detected.test/v1";
    remember_detected(open_ai, detected, Engine::Omlx);
    assert_eq!(
        settle_known_engine(open_ai, detected, EngineChoice::Auto, false),
        None
    );
    assert_eq!(known_engine(open_ai, detected), Some(Engine::Omlx));

    let named = "http://settle-named.test/v1";
    assert_eq!(
        settle_known_engine(open_ai, named, EngineChoice::Named(Engine::Ollama), false),
        Some(Engine::Ollama)
    );
    assert_eq!(known_engine(open_ai, named), Some(Engine::Ollama));
    assert_eq!(
        detected_engine(open_ai, named),
        None,
        "named is no detection"
    );
    assert_eq!(
        settle_known_engine(open_ai, named, EngineChoice::Auto, false),
        None
    );
    assert_eq!(known_engine(open_ai, named), None);

    assert_eq!(
        settle_known_engine(
            BackendProtocol::Anthropic,
            "https://cloud.test",
            EngineChoice::Auto,
            true
        ),
        Some(Engine::Anthropic)
    );
}
