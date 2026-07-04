use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Provider {
    Anthropic,
    OpenAi,
}

impl Provider {
    pub const ALL: [Self; 2] = [Self::Anthropic, Self::OpenAi];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
        }
    }

    pub fn from_id(provider: &str) -> Result<Self, ProviderParseError> {
        match provider {
            "anthropic" => Ok(Self::Anthropic),
            "openai" => Ok(Self::OpenAi),
            other => Err(ProviderParseError {
                provider: other.to_string(),
            }),
        }
    }

    /// Parse either a provider id (`anthropic` / `openai`) or a model id. A
    /// bare model id defaults to Anthropic; an unknown explicit `provider:model`
    /// prefix is an error.
    pub fn parse(value: &str) -> Result<Self, ProviderParseError> {
        if let Some((provider, _)) = value.split_once(':') {
            Self::from_id(provider)
        } else {
            Self::from_id(value).or(Ok(Self::Anthropic))
        }
    }

    pub fn split_model_id(model_id: &str) -> Result<(Self, &str), ProviderParseError> {
        if let Some((provider, model_name)) = model_id.split_once(':') {
            Ok((Self::from_id(provider)?, model_name))
        } else {
            Ok((Self::Anthropic, model_id))
        }
    }
}

impl fmt::Display for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderParseError {
    provider: String,
}

impl ProviderParseError {
    #[must_use]
    pub fn provider(&self) -> &str {
        &self.provider
    }
}

impl fmt::Display for ProviderParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "unsupported provider `{}`; lulu supports only `anthropic` and `openai`",
            self.provider
        )
    }
}

impl std::error::Error for ProviderParseError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_accepts_names_and_bare_model_default() {
        assert_eq!(Provider::parse("anthropic").unwrap(), Provider::Anthropic);
        assert_eq!(Provider::parse("openai").unwrap(), Provider::OpenAi);
        assert_eq!(Provider::parse("bare-model").unwrap(), Provider::Anthropic);
        assert_eq!(Provider::parse("openai:gpt-5").unwrap(), Provider::OpenAi);
    }

    #[test]
    fn explicit_unknown_provider_fails_loudly() {
        let error = Provider::parse("groq:llama").unwrap_err();
        assert_eq!(error.provider(), "groq");
        assert!(error.to_string().contains("unsupported provider `groq`"));
    }
}
