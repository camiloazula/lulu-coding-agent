//! What lulu knows of a model's server and limits:
//! the engine behind the endpoint and how it was known, each limit with its
//! source, the input budget those limits leave, and the engine's own setting
//! for its window. Built from config alone, so every frontend shows the
//! same facts without holding the live model; the words are
//! [`crate::present::model_fact_rows`].

use capabilities_core::budget::BudgetLadder;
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
}

/// What is known of a model's server and limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFacts {
    pub engine: EngineFound,
    pub limits: ModelLimits,
    /// The input budget the limits leave (`BudgetLadder::usable_input`),
    /// `None` while the window is unknown.
    pub input_budget: Option<usize>,
    /// The engine's own setting for the window it reports, when the window
    /// is the engine's (`providers::engine::window_knob`).
    pub knob: Option<&'static str>,
}

impl ModelFacts {
    /// The facts for `reference` under `cfg`.
    #[must_use]
    pub fn for_model(reference: &ModelRef, cfg: &Config) -> Self {
        let provider = &reference.provider;
        let engine = if let Some(engine) = cfg.provider_engine(provider).named() {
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
        };
        let limits = providers::model_limits(reference, cfg);
        let ladder = BudgetLadder::for_limits(&limits);
        let input_budget = ladder.is_bounded().then_some(ladder.usable_input);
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
            knob,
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
