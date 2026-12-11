use std::time::Duration;

use futures::StreamExt;
use model::{
    BackendProtocol, CompletionRequest, Engine, EngineChoice, Model, ModelRef, ToolChoice,
};
use secrecy::SecretString;

use crate::{AnthropicProvider, OpenAIProvider};

#[derive(Clone, Copy)]
enum Path {
    OpenAiStream,
    OpenAiComplete,
    AnthropicStream,
    AnthropicComplete,
    OpenAiModelInfosAndNative,
    AnthropicModelInfos,
    OpenAiListModels,
    AnthropicListModels,
    EngineDetectionAndProbes,
    EngineCheck,
    OpenAiTokenCount,
    AnthropicTokenCount,
    OpenAiModelInfosWithKey,
    AnthropicModelInfosWithKey,
    OpenAiStreamWithKey,
    OpenAiCompleteWithKey,
    AnthropicStreamWithKey,
    AnthropicCompleteWithKey,
    OpenAiListModelsWithKey,
    AnthropicListModelsWithKey,
    OpenAiEngineDetectionAndProbesWithKey,
    AnthropicEngineDetectionAndProbesWithKey,
    OpenAiEngineCheckWithKey,
    OpenAiTokenCountWithKey,
    AnthropicTokenCountWithKey,
}

#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    path: Path,
    provider: BackendProtocol,
    request_count: usize,
    key: Option<&'static str>,
}

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
async fn every_provider_request_path_sends_only_the_expected_auth_headers() {
    let cases = [
        Case {
            name: "OpenAI stream inference",
            path: Path::OpenAiStream,
            provider: BackendProtocol::OpenAi,
            request_count: 1,
            key: None,
        },
        Case {
            name: "OpenAI complete inference",
            path: Path::OpenAiComplete,
            provider: BackendProtocol::OpenAi,
            request_count: 1,
            key: None,
        },
        Case {
            name: "Anthropic stream inference",
            path: Path::AnthropicStream,
            provider: BackendProtocol::Anthropic,
            request_count: 1,
            key: None,
        },
        Case {
            name: "Anthropic complete inference",
            path: Path::AnthropicComplete,
            provider: BackendProtocol::Anthropic,
            request_count: 1,
            key: None,
        },
        Case {
            name: "OpenAI model infos and native probes",
            path: Path::OpenAiModelInfosAndNative,
            provider: BackendProtocol::OpenAi,
            request_count: 6,
            key: None,
        },
        Case {
            name: "Anthropic model infos",
            path: Path::AnthropicModelInfos,
            provider: BackendProtocol::Anthropic,
            request_count: 1,
            key: None,
        },
        Case {
            name: "OpenAI resolver model list",
            path: Path::OpenAiListModels,
            provider: BackendProtocol::OpenAi,
            request_count: 6,
            key: None,
        },
        Case {
            name: "Anthropic resolver model list",
            path: Path::AnthropicListModels,
            provider: BackendProtocol::Anthropic,
            request_count: 1,
            key: None,
        },
        Case {
            name: "engine detection and probes",
            path: Path::EngineDetectionAndProbes,
            provider: BackendProtocol::OpenAi,
            request_count: 4,
            key: None,
        },
        Case {
            name: "engine check",
            path: Path::EngineCheck,
            provider: BackendProtocol::OpenAi,
            request_count: 1,
            key: None,
        },
        Case {
            name: "OpenAI tokenizer count",
            path: Path::OpenAiTokenCount,
            provider: BackendProtocol::OpenAi,
            request_count: 1,
            key: None,
        },
        Case {
            name: "Anthropic tokenizer count",
            path: Path::AnthropicTokenCount,
            provider: BackendProtocol::Anthropic,
            request_count: 1,
            key: None,
        },
        Case {
            name: "OpenAI model infos with key",
            path: Path::OpenAiModelInfosWithKey,
            provider: BackendProtocol::OpenAi,
            request_count: 6,
            key: Some("fixture-key"),
        },
        Case {
            name: "Anthropic model infos with key",
            path: Path::AnthropicModelInfosWithKey,
            provider: BackendProtocol::Anthropic,
            request_count: 1,
            key: Some("fixture-key"),
        },
        Case {
            name: "OpenAI stream inference with key",
            path: Path::OpenAiStreamWithKey,
            provider: BackendProtocol::OpenAi,
            request_count: 1,
            key: Some("fixture-key"),
        },
        Case {
            name: "OpenAI complete inference with key",
            path: Path::OpenAiCompleteWithKey,
            provider: BackendProtocol::OpenAi,
            request_count: 1,
            key: Some("fixture-key"),
        },
        Case {
            name: "Anthropic stream inference with key",
            path: Path::AnthropicStreamWithKey,
            provider: BackendProtocol::Anthropic,
            request_count: 1,
            key: Some("fixture-key"),
        },
        Case {
            name: "Anthropic complete inference with key",
            path: Path::AnthropicCompleteWithKey,
            provider: BackendProtocol::Anthropic,
            request_count: 1,
            key: Some("fixture-key"),
        },
        Case {
            name: "OpenAI resolver model list with key",
            path: Path::OpenAiListModelsWithKey,
            provider: BackendProtocol::OpenAi,
            request_count: 6,
            key: Some("fixture-key"),
        },
        Case {
            name: "Anthropic resolver model list with key",
            path: Path::AnthropicListModelsWithKey,
            provider: BackendProtocol::Anthropic,
            request_count: 1,
            key: Some("fixture-key"),
        },
        Case {
            name: "OpenAI engine detection and probes with key",
            path: Path::OpenAiEngineDetectionAndProbesWithKey,
            provider: BackendProtocol::OpenAi,
            request_count: 4,
            key: Some("fixture-key"),
        },
        Case {
            name: "Anthropic engine detection and probes with key",
            path: Path::AnthropicEngineDetectionAndProbesWithKey,
            provider: BackendProtocol::Anthropic,
            request_count: 4,
            key: Some("fixture-key"),
        },
        Case {
            name: "OpenAI engine check with key",
            path: Path::OpenAiEngineCheckWithKey,
            provider: BackendProtocol::OpenAi,
            request_count: 1,
            key: Some("fixture-key"),
        },
        Case {
            name: "OpenAI tokenizer count with key",
            path: Path::OpenAiTokenCountWithKey,
            provider: BackendProtocol::OpenAi,
            request_count: 1,
            key: Some("fixture-key"),
        },
        Case {
            name: "Anthropic tokenizer count with key",
            path: Path::AnthropicTokenCountWithKey,
            provider: BackendProtocol::Anthropic,
            request_count: 1,
            key: Some("fixture-key"),
        },
    ];

    for case in cases {
        let (root, mut received) = crate::http::serve_recording().await;
        let openai_url = format!("{root}/v1");
        let api_key = case.key.map(SecretString::from);

        match case.path {
            Path::OpenAiStream
            | Path::OpenAiComplete
            | Path::OpenAiStreamWithKey
            | Path::OpenAiCompleteWithKey => {
                let provider = OpenAIProvider::with_optional_api_key(&openai_url, api_key, false);
                let model = provider.model("m");
                match case.path {
                    Path::OpenAiStream | Path::OpenAiStreamWithKey => {
                        for event in model.stream(request()).collect::<Vec<_>>().await {
                            event.unwrap_or_else(|error| panic!("{}: {error}", case.name));
                        }
                    }
                    _ => {
                        model
                            .complete(request())
                            .await
                            .unwrap_or_else(|error| panic!("{}: {error}", case.name));
                    }
                }
            }
            Path::AnthropicStream
            | Path::AnthropicComplete
            | Path::AnthropicStreamWithKey
            | Path::AnthropicCompleteWithKey => {
                let provider = AnthropicProvider::with_optional_api_key(&root, api_key, false);
                let model = provider.model("m");
                match case.path {
                    Path::AnthropicStream | Path::AnthropicStreamWithKey => {
                        for event in model.stream(request()).collect::<Vec<_>>().await {
                            event.unwrap_or_else(|error| panic!("{}: {error}", case.name));
                        }
                    }
                    _ => {
                        model
                            .complete(request())
                            .await
                            .unwrap_or_else(|error| panic!("{}: {error}", case.name));
                    }
                }
            }
            Path::OpenAiModelInfosAndNative | Path::OpenAiModelInfosWithKey => {
                OpenAIProvider::with_optional_api_key(&openai_url, api_key, false)
                    .list_model_infos()
                    .await
                    .unwrap_or_else(|error| panic!("{}: {error}", case.name));
            }
            Path::AnthropicModelInfos | Path::AnthropicModelInfosWithKey => {
                AnthropicProvider::with_optional_api_key(&root, api_key, false)
                    .list_model_infos()
                    .await
                    .unwrap_or_else(|error| panic!("{}: {error}", case.name));
            }
            Path::OpenAiListModels
            | Path::AnthropicListModels
            | Path::OpenAiListModelsWithKey
            | Path::AnthropicListModelsWithKey => {
                let mut config = config::Config::default();
                config.providers.insert(
                    model::ProviderName::new("wire").unwrap(),
                    config::schema::ProviderConfig {
                        protocol: Some(case.provider),
                        base_url: Some(root.clone()),
                        ..Default::default()
                    },
                );
                config
                    .set_resolved_key(&model::ProviderName::new("wire").unwrap(), api_key.clone());
                crate::resolver::list_models(
                    &model::ProviderName::new("wire").unwrap(),
                    &config,
                    Duration::from_secs(4),
                )
                .await
                .unwrap_or_else(|error| panic!("{}: {error}", case.name));
            }
            Path::EngineDetectionAndProbes
            | Path::OpenAiEngineDetectionAndProbesWithKey
            | Path::AnthropicEngineDetectionAndProbesWithKey => {
                let engine = crate::engine::ensure_detected(
                    case.provider,
                    if case.provider == BackendProtocol::OpenAi {
                        &openai_url
                    } else {
                        &root
                    },
                    api_key.as_ref(),
                    EngineChoice::Auto,
                    false,
                )
                .await;
                assert_eq!(engine, Engine::Generic, "{}", case.name);
            }
            Path::EngineCheck | Path::OpenAiEngineCheckWithKey => {
                let mut config = config::Config::default();
                config.providers.insert(
                    model::ProviderName::new("wire").unwrap(),
                    config::schema::ProviderConfig {
                        protocol: Some(case.provider),
                        base_url: Some(if case.provider == BackendProtocol::OpenAi {
                            openai_url.clone()
                        } else {
                            root.clone()
                        }),
                        engine: Some(EngineChoice::Named(Engine::Generic)),
                        ..Default::default()
                    },
                );
                config
                    .set_resolved_key(&model::ProviderName::new("wire").unwrap(), api_key.clone());
                crate::resolver::check_model_engine(
                    &ModelRef::new(model::ProviderName::new("wire").unwrap(), "m"),
                    &config,
                )
                .await
                .unwrap_or_else(|error| panic!("{}: {error}", case.name));
            }
            Path::OpenAiTokenCount
            | Path::AnthropicTokenCount
            | Path::OpenAiTokenCountWithKey
            | Path::AnthropicTokenCountWithKey => {
                let engine = if case.provider == BackendProtocol::OpenAi {
                    Engine::Vllm
                } else {
                    Engine::Omlx
                };
                crate::engine::ensure_detected(
                    case.provider,
                    if case.provider == BackendProtocol::OpenAi {
                        &openai_url
                    } else {
                        &root
                    },
                    api_key.as_ref(),
                    EngineChoice::Named(engine),
                    false,
                )
                .await;
                let base_url = if case.provider == BackendProtocol::OpenAi {
                    openai_url.as_str()
                } else {
                    root.as_str()
                };
                assert_eq!(
                    crate::engine::count_request_tokens(
                        case.provider,
                        base_url,
                        api_key.as_ref(),
                        &serde_json::json!({ "model": "m", "messages": [] }),
                    )
                    .await,
                    Some(7),
                    "{}",
                    case.name
                );
            }
        }

        for _ in 0..case.request_count {
            let request = tokio::time::timeout(Duration::from_secs(3), received.recv())
                .await
                .expect("loopback request arrived before timeout")
                .unwrap_or_else(|| panic!("{}: server ended without all requests", case.name));
            assert_auth_headers(&request, case.provider, case.key, case.name);
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(20), received.recv())
                .await
                .is_err(),
            "{} sent more than {} requests",
            case.name,
            case.request_count
        );
    }
}

fn request() -> CompletionRequest {
    CompletionRequest {
        messages: vec![model::Message::user("hi")],
        tools: Vec::new(),
        reasoning: None,
        max_tokens: Some(8),
        tool_choice: ToolChoice::Auto,
    }
}

fn assert_auth_headers(
    request: &crate::http::RecordedRequest,
    provider: BackendProtocol,
    key: Option<&str>,
    case: &str,
) {
    let header = |name: &str| {
        request
            .headers
            .iter()
            .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    };
    match (provider, key) {
        (BackendProtocol::OpenAi, Some(key)) => {
            assert_eq!(
                header("authorization"),
                Some(format!("Bearer {key}").as_str()),
                "{case} {}",
                request.path
            );
            assert_eq!(header("x-api-key"), None, "{case} {}", request.path);
            assert_eq!(header("anthropic-version"), None, "{case} {}", request.path);
        }
        (BackendProtocol::Anthropic, Some(key)) => {
            assert_eq!(header("authorization"), None, "{case} {}", request.path);
            assert_eq!(header("x-api-key"), Some(key), "{case} {}", request.path);
            assert_eq!(
                header("anthropic-version"),
                Some("2023-06-01"),
                "{case} {}",
                request.path
            );
        }
        (BackendProtocol::OpenAi, None) => {
            assert_eq!(header("authorization"), None, "{case} {}", request.path);
            assert_eq!(header("x-api-key"), None, "{case} {}", request.path);
            assert_eq!(header("anthropic-version"), None, "{case} {}", request.path);
        }
        (BackendProtocol::Anthropic, None) => {
            assert_eq!(header("authorization"), None, "{case} {}", request.path);
            assert_eq!(header("x-api-key"), None, "{case} {}", request.path);
            assert_eq!(
                header("anthropic-version"),
                Some("2023-06-01"),
                "{case} {}",
                request.path
            );
        }
    }
    assert!(!request.method.is_empty());
}
