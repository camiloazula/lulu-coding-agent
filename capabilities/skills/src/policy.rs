pub(crate) const DEFAULT_TRUST_PROJECT_SKILLS: TrustMode = TrustMode::Prompt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrustMode {
    Prompt,
    Never,
}

impl TrustMode {
    const ALL: [Self; 2] = [Self::Prompt, Self::Never];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Never => "never",
        }
    }

    pub(crate) fn from_config(value: Option<&str>) -> Self {
        value
            .and_then(|raw| Self::ALL.into_iter().find(|mode| mode.as_str() == raw))
            .unwrap_or(DEFAULT_TRUST_PROJECT_SKILLS)
    }
}

impl Default for TrustMode {
    fn default() -> Self {
        DEFAULT_TRUST_PROJECT_SKILLS
    }
}
