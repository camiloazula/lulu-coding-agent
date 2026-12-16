//! Which server is behind a `base_url` (`docs/design/engines.md`).
//!
//! A provider is the wire protocol (Anthropic Messages, `OpenAI` Chat
//! Completions); an engine is the server that speaks it. The same oMLX serves
//! both protocols, so the engine is a property of the endpoint, not of the
//! provider.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The canonical identity of an inference server. `Generic` is a server lulu
/// does not know, handled by the generic adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Engine {
    Generic,
    Omlx,
    Ollama,
    LmStudio,
    LlamaCpp,
    MlxLm,
    Vllm,
    Sglang,
    Splash,
    Anthropic,
    OpenAi,
    OpenRouter,
}

impl Engine {
    /// Every engine.
    pub const ALL: [Self; 12] = [
        Self::Generic,
        Self::Omlx,
        Self::Ollama,
        Self::LmStudio,
        Self::LlamaCpp,
        Self::MlxLm,
        Self::Vllm,
        Self::Sglang,
        Self::Splash,
        Self::Anthropic,
        Self::OpenAi,
        Self::OpenRouter,
    ];

    /// The name config and the UI use for it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Generic => "generic",
            Self::Omlx => "omlx",
            Self::Ollama => "ollama",
            Self::LmStudio => "lmstudio",
            Self::LlamaCpp => "llamacpp",
            Self::MlxLm => "mlx-lm",
            Self::Vllm => "vllm",
            Self::Sglang => "sglang",
            Self::Splash => "splash",
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
            Self::OpenRouter => "openrouter",
        }
    }

    /// The name a person knows it by.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Generic => "generic",
            Self::Omlx => "oMLX",
            Self::Ollama => "Ollama",
            Self::LmStudio => "LM Studio",
            Self::LlamaCpp => "llama.cpp",
            Self::MlxLm => "mlx_lm",
            Self::Vllm => "vLLM",
            Self::Sglang => "SGLang",
            Self::Splash => "Splash",
            Self::Anthropic => "Anthropic",
            Self::OpenAi => "OpenAI",
            Self::OpenRouter => "OpenRouter",
        }
    }
}

impl fmt::Display for Engine {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A name that is not an engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineParseError(pub String);

impl fmt::Display for EngineParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = Engine::ALL.iter().map(|engine| engine.as_str()).collect();
        write!(
            formatter,
            "unknown engine `{}`: use auto or one of {}",
            self.0,
            names.join(", ")
        )
    }
}

impl std::error::Error for EngineParseError {}

impl FromStr for Engine {
    type Err = EngineParseError;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        let name = name.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|engine| engine.as_str() == name)
            .ok_or(EngineParseError(name))
    }
}

/// What a provider section says about its engine: detect it (`auto`, the
/// default), or use the one named and skip detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EngineChoice {
    #[default]
    Auto,
    Named(Engine),
}

impl EngineChoice {
    /// The engine named in config, if any.
    #[must_use]
    pub const fn named(self) -> Option<Engine> {
        match self {
            Self::Auto => None,
            Self::Named(engine) => Some(engine),
        }
    }
}

impl fmt::Display for EngineChoice {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auto => formatter.write_str("auto"),
            Self::Named(engine) => engine.fmt(formatter),
        }
    }
}

impl FromStr for EngineChoice {
    type Err = EngineParseError;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        if name.trim().eq_ignore_ascii_case("auto") {
            return Ok(Self::Auto);
        }
        name.parse().map(Self::Named)
    }
}

impl Serialize for EngineChoice {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for EngineChoice {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        name.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_engine_round_trips_its_name() {
        for engine in Engine::ALL {
            assert_eq!(engine.as_str().parse::<Engine>(), Ok(engine));
            assert_eq!(
                engine.as_str().parse::<EngineChoice>(),
                Ok(EngineChoice::Named(engine))
            );
            assert!(!engine.label().is_empty());
        }
        assert_eq!("AUTO".parse::<EngineChoice>(), Ok(EngineChoice::Auto));
        assert!("vllm2".parse::<Engine>().is_err());
    }

    /// The eleven engines with an adapter and `Generic`: anything else is a
    /// generic server. Adding an engine back fails this list.
    #[test]
    fn only_the_eleven_engines_with_an_adapter_and_generic_are_named() {
        let names: Vec<&str> = Engine::ALL.iter().map(|engine| engine.as_str()).collect();
        assert_eq!(
            names,
            [
                "generic",
                "omlx",
                "ollama",
                "lmstudio",
                "llamacpp",
                "mlx-lm",
                "vllm",
                "sglang",
                "splash",
                "anthropic",
                "openai",
                "openrouter",
            ]
        );
        assert_eq!(Engine::ALL.len(), 12);
        for removed in ["litellm", "tgi", "koboldcpp", "localai", "jan"] {
            assert!(removed.parse::<Engine>().is_err(), "{removed}");
            assert!(removed.parse::<EngineChoice>().is_err(), "{removed}");
        }
    }

    /// A removed engine's name is refused with the engines that are valid.
    #[test]
    fn a_removed_engine_is_refused_with_the_valid_ones() {
        let Err(error) = "litellm".parse::<Engine>() else {
            panic!("a removed engine does not parse");
        };
        let message = error.to_string();
        assert!(message.starts_with("unknown engine `litellm`"), "{message}");
        for engine in Engine::ALL {
            assert!(message.contains(engine.as_str()), "{message}");
        }
        for removed in ["tgi", "koboldcpp", "localai", "jan"] {
            assert!(!message.contains(removed), "{message}");
        }
    }

    #[test]
    fn a_choice_reads_and_writes_as_its_name() {
        let named: EngineChoice = serde_json::from_str("\"lmstudio\"").unwrap();
        assert_eq!(named, EngineChoice::Named(Engine::LmStudio));
        assert_eq!(serde_json::to_string(&named).unwrap(), "\"lmstudio\"");
        let auto: EngineChoice = serde_json::from_str("\"auto\"").unwrap();
        assert_eq!(auto, EngineChoice::Auto);
        assert!(serde_json::from_str::<EngineChoice>("\"nope\"").is_err());
    }
}
