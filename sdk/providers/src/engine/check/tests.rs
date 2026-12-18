//! `lulu engine check`: naming and recording answers, and when an overflow is tried.

use super::*;

fn exchange(method: &'static str, path: &str, status: u16, body: &str) -> Exchange {
    Exchange {
        method,
        path: path.to_string(),
        status,
        body: body.to_string(),
    }
}

/// Recorded answers are named the way the adapters' fixtures are.
#[test]
fn answers_are_named_like_the_fixtures() {
    let name = |step, method, path, status, body| {
        fixture_name(step, &exchange(method, path, status, body), "")
    };
    let read = |path| name(CheckStage::Read, "GET", path, 200, "{}");
    assert_eq!(read("v1/models").as_deref(), Some("models.json"));
    assert_eq!(read("v1/models?limit=1000").as_deref(), Some("models.json"));
    assert_eq!(read("api/ps").as_deref(), Some("api-ps.json"));
    // `/api/show` is read on every Ollama check but never recorded: its
    // live body holds the template and local paths.
    assert_eq!(
        name(CheckStage::Read, "POST", "api/show", 200, "{}"),
        None,
        "a recording must not overwrite the trimmed api-show.json"
    );
    assert_eq!(read("api/v1/models").as_deref(), Some("api-v1-models.json"));
    assert_eq!(read("props?model=m").as_deref(), Some("props.json"));
    assert_eq!(read("server_info").as_deref(), Some("server-info.json"));
    assert_eq!(
        read(".well-known/localai.json").as_deref(),
        Some("well-known.json")
    );
    assert_eq!(
        read("v1/models/openai/gpt-4/endpoints").as_deref(),
        Some("endpoints.json")
    );
    assert_eq!(
        name(CheckStage::Read, "GET", "", 200, "Ollama is running").as_deref(),
        Some("root.txt")
    );
    assert_eq!(name(CheckStage::Read, "GET", "info", 404, ""), None);
    assert_eq!(
        name(CheckStage::Count, "POST", "tokenize", 200, "{}").as_deref(),
        Some("tokenize.json")
    );
    assert_eq!(name(CheckStage::Count, "POST", "tokenize", 500, "{}"), None);
    assert_eq!(
        name(CheckStage::Overflow, "POST", "v1/messages", 400, "{}").as_deref(),
        Some("error-overflow.json")
    );
    assert_eq!(
        name(
            CheckStage::Overflow,
            "POST",
            "v1/chat/completions",
            200,
            "{}"
        )
        .as_deref(),
        Some("overflow-accepted.json")
    );
}

/// `recorded_files` on one run of two answers: each answer under the
/// engine's folder, and its sidecar naming the command, the version (none
/// known), the request at the server's root and the day.
#[test]
fn a_runs_answers_are_written_with_their_sidecars() {
    let recorded = [
        Recorded {
            name: "models.json".to_string(),
            exchange: exchange("GET", "v1/models", 200, "{\"data\":[]}"),
        },
        Recorded {
            name: "error-effort-max.json".to_string(),
            exchange: exchange("POST", "v1/chat/completions", 400, "bad effort"),
        },
    ];
    let files = recorded_files(
        &recorded,
        &RecordedRun {
            engine: Engine::Vllm,
            endpoint: "http://h:8000/v1/",
            version: None,
            model: "qwen3",
            date: "2026-12-17",
            command: "lulu engine check --efforts",
        },
    );
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    assert_eq!(
        files,
        [
            ("vllm/models.json", "{\"data\":[]}"),
            (
                "vllm/models.json.provenance",
                "provenance: live (lulu engine check --efforts)\nversion: unknown\n\
                 from: GET http://h:8000/v1/models (HTTP 200), model qwen3, on 2026-12-17\n",
            ),
            ("vllm/error-effort-max.json", "bad effort"),
            (
                "vllm/error-effort-max.json.provenance",
                "provenance: live (lulu engine check --efforts)\nversion: unknown\n\
                 from: POST http://h:8000/v1/chat/completions (HTTP 400), model qwen3, \
                 on 2026-12-17\n",
            ),
        ]
    );
}

#[test]
fn a_recording_carries_live_provenance() {
    let report = EngineReport {
        endpoint: "http://127.0.0.1:11434/v1".to_string(),
        model: "qwen3".to_string(),
        engine: Engine::Ollama,
        how: EngineFound::Detected,
        version: Some("0.35.0".to_string()),
        limits: None,
        count: CountCheck::NoEndpoint,
        overflow: OverflowCheck::Skipped(NoOverflow::NotLocal),
        recorded: vec![Recorded {
            name: "api-ps.json".to_string(),
            exchange: exchange("GET", "api/ps", 200, "{\"models\":[]}"),
        }],
    };
    let files = recording_files(&report, "2026-10-02");
    assert_eq!(
        files,
        vec![
            (
                "ollama/api-ps.json".to_string(),
                "{\"models\":[]}".to_string()
            ),
            (
                "ollama/api-ps.json.provenance".to_string(),
                "provenance: live (lulu engine check)\nversion: 0.35.0\nfrom: GET http://127.0.0.1:11434/api/ps (HTTP 200), model qwen3, on 2026-10-02\n"
                    .to_string()
            ),
        ]
    );
}

/// The whole check over the wire, against a loopback replaying oMLX's
/// fixtures: what it reports, and a recording the adapter reads the same
/// way it reads the fixtures.
#[tokio::test]
async fn checks_and_records_an_omlx_server() {
    use crate::engine::tier1_tests::fixture;
    let (base, requests) = crate::engine::tier2_tests::serve_with_status(
        vec![
            ("/v1/models", 200, fixture("omlx/models.json")),
            ("/v1/messages/count_tokens", 200, fixture("omlx/count.json")),
            ("/v1/messages", 400, fixture("omlx/error-overflow.json")),
        ],
        "server: uvicorn\r\n",
    )
    .await;
    let model = "NVIDIA-Nemotron-3.5-Lightning-30B-A3B-4bit";
    let key = SecretString::from("k");
    let report = check_engine(
        BackendProtocol::Anthropic,
        &base,
        &key,
        model,
        EngineChoice::Auto,
        false,
    )
    .await;
    assert_eq!(report.engine, Engine::Omlx);
    assert_eq!(report.how, EngineFound::Detected);
    let window = Limit::new(262_144, LimitSource::Engine);
    assert_eq!(report.limits.and_then(|limits| limits.window), Some(window));
    assert_eq!(
        report.count,
        CountCheck::Counted {
            path: "v1/messages/count_tokens",
            tokens: 288
        }
    );
    assert!(
        matches!(
            report.overflow,
            OverflowCheck::Rejected {
                words: 262_145,
                status: 400,
                error: ModelError::ContextOverflow {
                    window: Some(262_144)
                }
            }
        ),
        "{:?}",
        report.overflow
    );
    // The oversized request asked for one token, with a prompt over the
    // window.
    let sent = requests
        .lock()
        .expect("requests")
        .iter()
        .find(|request| request.starts_with("POST /v1/messages "))
        .cloned()
        .expect("the oversized request");
    let body: Value =
        serde_json::from_str(sent.split_once("\r\n\r\n").map_or("", |(_, body)| body))
            .expect("a JSON body");
    assert_eq!(body["max_tokens"], 1);
    let prompt = body["messages"][0]["content"].as_str().expect("the prompt");
    assert!(prompt.split_whitespace().count() > 262_144);

    let names: Vec<&str> = report
        .recorded
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(names, ["models.json", "count.json", "error-overflow.json"]);
    let files: std::collections::HashMap<String, String> =
        recording_files(&report, "2026-10-02").into_iter().collect();
    let recorded = |name: &str| files[&format!("omlx/{name}")].clone();
    assert_eq!(recorded("models.json"), fixture("omlx/models.json"));
    // What the adapter reads from the recording is what it reads from
    // the fixture.
    let models: Value = serde_json::from_str(&recorded("models.json")).expect("JSON");
    assert_eq!(
        adapter::omlx_limits(&models, model),
        Some(ModelLimits::with_window(262_144, LimitSource::Engine))
    );
    let count: Value = serde_json::from_str(&recorded("count.json")).expect("JSON");
    assert_eq!(adapter::counted(&count, "input_tokens"), Some(288));
    assert!(files["omlx/models.json.provenance"].starts_with("provenance: live"));
}

/// Only a local server that is not a gateway, with a window it enforces
/// itself, is sent the oversized request: a gateway could pass it to a
/// paid upstream, and an advertised window is not the server's limit.
#[test]
fn only_a_local_server_with_its_own_window_gets_an_overflow() {
    let engine = Some(Limit::new(8_192, LimitSource::Engine));
    let advertised = Some(Limit::new(8_192, LimitSource::Advertised));
    assert_eq!(overflow_target(ServerStanding::Local, engine), Ok(8_192));
    assert!(overflow_target(ServerStanding::Local, None).is_err());
    assert!(overflow_target(ServerStanding::Remote, engine).is_err());
    assert!(
        overflow_target(ServerStanding::Gateway, engine).is_err(),
        "a gateway"
    );
    assert!(overflow_target(ServerStanding::Local, advertised).is_err());
}

/// Under the Anthropic protocol, an engine whose own shape is `OpenAI`'s
/// keeps its count and overflow answers apart with a suffix; oMLX and the
/// Anthropic cloud, whose own it is, do not. Reads answer the same in
/// either protocol and keep their names.
#[test]
fn anthropic_answers_of_an_openai_shaped_engine_are_named_apart() {
    let count = exchange("POST", "v1/messages/count_tokens", 200, "{}");
    let list = exchange("GET", "v1/models", 200, "{}");
    let suffix = |engine, provider, step| Names::new(engine, provider).suffix(step);
    for engine in [Engine::Vllm, Engine::LlamaCpp] {
        assert_eq!(
            suffix(engine, BackendProtocol::Anthropic, CheckStage::Count),
            "-anthropic"
        );
        assert_eq!(
            suffix(engine, BackendProtocol::OpenAi, CheckStage::Count),
            ""
        );
    }
    for engine in [Engine::Omlx, Engine::Anthropic] {
        assert_eq!(
            suffix(engine, BackendProtocol::Anthropic, CheckStage::Count),
            ""
        );
    }
    for engine in [Engine::LlamaCpp, Engine::Vllm, Engine::OpenRouter] {
        assert_eq!(
            suffix(engine, BackendProtocol::Anthropic, CheckStage::Read),
            "",
            "{engine:?}"
        );
    }
    assert_eq!(
        fixture_name(CheckStage::Read, &list, "").as_deref(),
        Some("models.json")
    );
    assert_eq!(
        fixture_name(CheckStage::Count, &count, "-anthropic").as_deref(),
        Some("count-anthropic.json")
    );
    let refusal = exchange("POST", "v1/messages", 400, "{}");
    assert_eq!(
        fixture_name(CheckStage::Overflow, &refusal, "-anthropic").as_deref(),
        Some("error-overflow-anthropic.json")
    );
}
