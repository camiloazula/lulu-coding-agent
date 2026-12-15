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
    /// is the engine's and below the model's training maximum, if that is
    /// known (`providers::engine::window_knob`).
    pub knob: Option<&'static str>,
}

impl ModelFacts {
    /// The engine's own setting for the window it reports, offered while that
    /// window is the engine's and can still grow: not once it sits at the
    /// model's training maximum, where that is known.
    fn knob_for(engine: EngineFound, limits: &ModelLimits) -> Option<&'static str> {
        let raisable = limits.window.is_some_and(|window| {
            window.source == LimitSource::Engine
                && limits
                    .training_max
                    .is_none_or(|training_max| window.tokens < training_max)
        });
        engine
            .engine()
            .and_then(providers::engine::window_knob)
            .filter(|_| raisable)
    }

    /// The facts for `reference` under `cfg`.
    #[must_use]
    pub fn for_model(reference: &ModelRef, cfg: &Config) -> Self {
        let engine = Self::engine_of(reference, cfg);
        let limits = providers::model_limits(reference, cfg);
        let plan = WindowPlan::compute(&limits, &Self::profile_of(reference, cfg));
        let input_budget = plan.is_bounded().then_some(plan.usable_input);
        let knob = Self::knob_for(engine, &limits);
        Self {
            engine,
            limits,
            input_budget,
            plan,
            knob,
        }
    }

    /// The profile of the engine behind `reference`, as the model the agent
    /// runs reports it (`Model::engine_profile`): the engine as seen over the
    /// API the provider speaks, `UNKNOWN` while the engine is not known. The
    /// one place the gauge, the plan and the thinking switch read the profile
    /// from (the TUI gauge, `App::engine_profile`, and ACP too), so a frontend
    /// and the agent plan from the same one (#328): the
    /// model reads the endpoint cache, and building it settles in that cache
    /// what config names (`providers::resolver::resolve_model`).
    #[must_use]
    pub fn profile_of(reference: &ModelRef, cfg: &Config) -> model::EngineProfile {
        cfg.protocol_of(&reference.provider)
            .map_or(model::EngineProfile::UNKNOWN, |protocol| {
                Self::engine_of(reference, cfg).profile_for(protocol, reference, cfg)
            })
    }

    /// Whether the engine behind `reference` has an independent thinking
    /// switch its profile records (an off switch beside the effort), so that
    /// thinking can be turned on and off apart from the effort level. Unknown
    /// is not a switch.
    #[must_use]
    pub fn has_thinking_switch(reference: &ModelRef, cfg: &Config) -> bool {
        Self::profile_of(reference, cfg).thinking.has_off_switch()
    }

    /// The plan a frontend's context gauge draws against a `window` the agent
    /// reported (`AgentEvent::ContextUsage`): the selected model's other
    /// limits (an engine's input limit, one learned from an out-of-memory
    /// refusal) shape it as they shape the agent's budget, so the gauge's
    /// thresholds are where the agent acts. `window` 0 is unknown. One copy
    /// for the TUI's gauge and the app's meter.
    #[must_use]
    pub fn gauge_plan(reference: Option<&ModelRef>, cfg: &Config, window: usize) -> WindowPlan {
        let mut limits = reference.map_or(ModelLimits::UNKNOWN, |model| {
            providers::model_limits(model, cfg)
        });
        limits.window = (window > 0).then(|| {
            let source = limits
                .window
                .map_or(LimitSource::Engine, |limit| limit.source);
            model::Limit::new(window, source)
        });
        let profile = reference.map_or(model::EngineProfile::UNKNOWN, |model| {
            Self::profile_of(model, cfg)
        });
        WindowPlan::compute(&limits, &profile)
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
mod tests;
