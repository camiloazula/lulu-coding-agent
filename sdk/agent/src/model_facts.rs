//! What lulu knows of a model's server and limits:
//! the engine behind the endpoint and how it was known, each limit with its
//! source, the input budget those limits leave, and the engine's own setting
//! for its window. Built from config alone, so every frontend shows the
//! same facts without holding the live model; the words are
//! [`crate::present::model_fact_rows`].

use capabilities_core::budget::WindowPlan;
use config::Config;
use model::{BackendProtocol, Engine, LimitSource, ModelLimits, ModelRef};

/// How the engine behind a model's endpoint is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineFound {
    /// Detected from the server's own answers.
    Detected(Engine),
    /// Named in the provider section's `engine`.
    Configured(Engine),
    /// The provider's own endpoint (`base_url` unset).
    OfficialCloud(Engine),
    /// Not detected yet: detection runs when the model is loaded, and a
    /// server that did not answer is tried again on the next load.
    NotDetected,
}

impl EngineFound {
    #[must_use]
    pub const fn engine(self) -> Option<Engine> {
        match self {
            Self::Detected(engine) | Self::Configured(engine) | Self::OfficialCloud(engine) => {
                Some(engine)
            }
            Self::NotDetected => None,
        }
    }

    /// What lulu records about the engine, `UNKNOWN` while it is not known.
    #[must_use]
    pub fn profile(self) -> model::EngineProfile {
        self.engine().map_or(
            model::EngineProfile::UNKNOWN,
            providers::engine::engine_profile,
        )
    }

    /// The same, as seen over `protocol` for `reference`: a thinking switch
    /// only where the engine's adapter writes the off instruction on that
    /// API, and for the clouds whose control is per model, the control the
    /// endpoint's model list published for that model.
    #[must_use]
    pub fn profile_for(
        self,
        protocol: BackendProtocol,
        reference: &ModelRef,
        cfg: &Config,
    ) -> model::EngineProfile {
        self.engine()
            .map_or(model::EngineProfile::UNKNOWN, |engine| {
                providers::engine::profile_for(
                    protocol,
                    &providers::resolver::resolved_base_url(&reference.provider, cfg),
                    engine,
                    &reference.id,
                )
            })
    }
}

/// What is known of a model's server and limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFacts {
    pub engine: EngineFound,
    pub limits: ModelLimits,
    /// The input budget the limits leave (`WindowPlan::usable_input`),
    /// `None` while the window is unknown.
    pub input_budget: Option<usize>,
    /// The plan the limits and the engine make: what each part of a request
    /// may take ([`crate::present::plan_rows`]).
    pub plan: WindowPlan,
    /// The engine's own setting for the window it reports, when the window
    /// is the engine's (`providers::engine::window_knob`).
    pub knob: Option<&'static str>,
}

impl ModelFacts {
    /// The facts for `reference` under `cfg`.
    #[must_use]
    pub fn for_model(reference: &ModelRef, cfg: &Config) -> Self {
        let engine = Self::engine_of(reference, cfg);
        let limits = providers::model_limits(reference, cfg);
        let plan = WindowPlan::compute(&limits, &engine.profile());
        let input_budget = plan.is_bounded().then_some(plan.usable_input);
        let engine_window = limits
            .window
            .is_some_and(|window| window.source == LimitSource::Engine);
        let knob = engine
            .engine()
            .and_then(providers::engine::window_knob)
            .filter(|_| engine_window);
        Self {
            engine,
            limits,
            input_budget,
            plan,
            knob,
        }
    }

    /// Whether the engine behind `reference` has an independent thinking
    /// switch its profile records (an off switch beside the effort), so that
    /// thinking can be turned on and off apart from the effort level. Unknown
    /// is not a switch.
    #[must_use]
    pub fn has_thinking_switch(reference: &ModelRef, cfg: &Config) -> bool {
        cfg.protocol_of(&reference.provider)
            .is_some_and(|protocol| {
                Self::engine_of(reference, cfg)
                    .profile_for(protocol, reference, cfg)
                    .thinking
                    .has_off_switch()
            })
    }

    /// How the engine behind `reference`'s endpoint is known.
    #[must_use]
    pub fn engine_of(reference: &ModelRef, cfg: &Config) -> EngineFound {
        let provider = &reference.provider;
        if let Some(engine) = cfg.provider_engine(provider).named() {
            EngineFound::Configured(engine)
        } else if let Some(protocol) = cfg.protocol_of(provider) {
            if cfg.provider_base_url(provider).is_none() {
                EngineFound::OfficialCloud(match protocol {
                    BackendProtocol::Anthropic => Engine::Anthropic,
                    BackendProtocol::OpenAi => Engine::OpenAi,
                })
            } else {
                let endpoint = providers::resolver::resolved_base_url(provider, cfg);
                providers::detected_engine(protocol, &endpoint)
                    .map_or(EngineFound::NotDetected, EngineFound::Detected)
            }
        } else {
            // A provider whose protocol cannot be resolved has no engine to know.
            EngineFound::NotDetected
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::ProviderName;

    fn local(endpoint: &str, engine: Option<model::EngineChoice>) -> Config {
        let mut cfg = Config::default();
        cfg.providers.insert(
            ProviderName::openai(),
            config::schema::ProviderConfig {
                base_url: Some(endpoint.into()),
                engine,
                ..Default::default()
            },
        );
        cfg
    }

    #[test]
    fn the_official_cloud_is_its_own_engine_with_published_limits() {
        let reference: ModelRef = "openai:gpt-4o".parse().unwrap();
        let facts = ModelFacts::for_model(&reference, &Config::default());
        assert_eq!(facts.engine, EngineFound::OfficialCloud(Engine::OpenAi));
        assert_eq!(
            facts.limits.window.map(|window| window.source),
            Some(LimitSource::CloudFacts)
        );
        assert!(facts.input_budget.is_some());
        assert_eq!(facts.knob, None, "no setting to change on a cloud");
    }

    #[test]
    fn a_configured_engine_is_named_and_an_unknown_window_has_no_budget() {
        let reference: ModelRef = "openai:m".parse().unwrap();
        let cfg = local(
            "http://model-facts-configured.test/v1",
            Some(model::EngineChoice::Named(Engine::Ollama)),
        );
        let facts = ModelFacts::for_model(&reference, &cfg);
        assert_eq!(facts.engine, EngineFound::Configured(Engine::Ollama));
        assert_eq!(facts.limits, ModelLimits::UNKNOWN);
        assert_eq!(facts.input_budget, None);
        assert_eq!(
            facts.knob, None,
            "the knob goes with a window the engine reports"
        );
    }

    /// An engine's thinking switch is the one its adapter writes on the API
    /// the provider speaks: llama.cpp has one over Chat Completions, none over
    /// Messages (its spec states no thinking control there), so `thinking off`
    /// is not offered for a Messages provider.
    #[test]
    fn a_thinking_switch_follows_the_protocol_the_provider_speaks() {
        let named = Some(model::EngineChoice::Named(Engine::LlamaCpp));
        let chat = local("http://model-facts-llamacpp.test/v1", named);
        let reference: ModelRef = "openai:m".parse().unwrap();
        assert!(ModelFacts::has_thinking_switch(&reference, &chat));

        let mut messages = Config::default();
        messages.providers.insert(
            ProviderName::new("lab").unwrap(),
            config::schema::ProviderConfig {
                protocol: Some(BackendProtocol::Anthropic),
                base_url: Some("http://model-facts-llamacpp-messages.test".into()),
                engine: named,
                ..Default::default()
            },
        );
        let reference: ModelRef = "lab:m".parse().unwrap();
        assert!(!ModelFacts::has_thinking_switch(&reference, &messages));
    }

    /// A cloud's thinking switch is per model: once the model list is read
    /// (as a model switch does, in the background), a model that lists the
    /// `enabled` thinking type has a switch and one that lists it
    /// unsupported (always-on thinking) has none; before the read, neither.
    #[tokio::test]
    async fn a_clouds_thinking_switch_follows_its_model_list() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let list = serde_json::json!({
            "data": [
                {
                    "id": "switchable",
                    "max_input_tokens": 200_000,
                    "max_tokens": 64_000,
                    "capabilities": {
                        "effort": { "supported": false },
                        "thinking": { "supported": true, "types": {
                            "adaptive": { "supported": false },
                            "enabled": { "supported": true }
                        } }
                    }
                },
                {
                    "id": "always-on",
                    "max_input_tokens": 1_000_000,
                    "max_tokens": 128_000,
                    "capabilities": {
                        "effort": { "supported": true },
                        "thinking": { "supported": true, "types": {
                            "adaptive": { "supported": true },
                            "enabled": { "supported": false }
                        } }
                    }
                }
            ],
            "has_more": false
        })
        .to_string();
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
        cfg.providers.insert(
            ProviderName::new("cloud").unwrap(),
            config::schema::ProviderConfig {
                protocol: Some(BackendProtocol::Anthropic),
                base_url: Some(endpoint.clone()),
                engine: Some(model::EngineChoice::Named(Engine::Anthropic)),
                ..Default::default()
            },
        );
        let switchable: ModelRef = "cloud:switchable".parse().unwrap();
        let always_on: ModelRef = "cloud:always-on".parse().unwrap();
        // The engine is named in config; nothing has been read yet.
        providers::engine::ensure_detected(
            BackendProtocol::Anthropic,
            &endpoint,
            None,
            model::EngineChoice::Named(Engine::Anthropic),
            false,
        )
        .await;
        for reference in [&switchable, &always_on] {
            assert!(!ModelFacts::has_thinking_switch(reference, &cfg));
            providers::engine::read_engine_limits(
                BackendProtocol::Anthropic,
                &endpoint,
                None,
                &reference.id,
            )
            .await
            .expect("listed");
        }
        assert!(ModelFacts::has_thinking_switch(&switchable, &cfg));
        assert!(!ModelFacts::has_thinking_switch(&always_on, &cfg));
    }

    #[test]
    fn an_endpoint_not_yet_detected_says_so() {
        let reference: ModelRef = "openai:m".parse().unwrap();
        let facts = ModelFacts::for_model(
            &reference,
            &local("http://model-facts-undetected.test/v1", None),
        );
        assert_eq!(facts.engine, EngineFound::NotDetected);
    }
}
