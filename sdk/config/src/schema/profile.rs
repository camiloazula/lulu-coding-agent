//! The agent convention profile: which instruction files and skill folders a
//! session reads.
//!
//! The config keeps the default (`profile:`); a session can choose another
//! for itself, as the SDK's `profile` live setting (see
//! `capabilities_core::profile_setting`).

use super::Config;

/// The profile a session uses when the config names none (or names one this
/// build does not know).
pub const DEFAULT_PROFILE: Profile = Profile::Agents;

/// An agent convention profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Profile {
    /// `AGENTS.md` and `.agents/skills` (Codex, Antigravity, generic agents).
    Agents,
    /// `CLAUDE.md` and `.claude/skills`.
    Claude,
}

impl Profile {
    pub const ALL: [Self; 2] = [Self::Agents, Self::Claude];

    /// The canonical name, as the config and the live setting spell it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agents => "agents",
            Self::Claude => "claude",
        }
    }

    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Self::Agents => "Agents",
            Self::Claude => "Claude",
        }
    }

    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            Self::Agents => "AGENTS.md conventions for Codex, Antigravity, and generic agents.",
            Self::Claude => "Claude conventions: CLAUDE.md and .claude/skills.",
        }
    }

    /// The project guides this profile reads, in order of preference.
    #[must_use]
    pub fn instruction_files(self) -> &'static [&'static str] {
        match self {
            Self::Agents => &["AGENTS.md"],
            Self::Claude => &["CLAUDE.md"],
        }
    }

    /// The skill folders this profile reads, relative to the home directory
    /// and to the workspace root.
    #[must_use]
    pub fn skill_roots(self) -> &'static [&'static str] {
        match self {
            Self::Agents => &[".agents/skills", ".codex/skills"],
            Self::Claude => &[".claude/skills"],
        }
    }

    /// The profile `value` names: its canonical name or an alias, without
    /// regard to case or surrounding space.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "agents" | "agent" | "standard" | "codex" | "antigravity" | "google" | "gemini" => {
                Some(Self::Agents)
            }
            "claude" => Some(Self::Claude),
            _ => None,
        }
    }
}

impl Default for Profile {
    fn default() -> Self {
        DEFAULT_PROFILE
    }
}

impl Config {
    /// The configured default profile; [`DEFAULT_PROFILE`] when the config
    /// names none or one this build does not know.
    #[must_use]
    pub fn profile(&self) -> Profile {
        self.profile
            .as_deref()
            .and_then(Profile::parse)
            .unwrap_or(DEFAULT_PROFILE)
    }

    /// Make `profile` the configured default, in its canonical spelling.
    pub fn set_profile(&mut self, profile: Profile) {
        self.profile = Some(profile.as_str().to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_parse_accepts_aliases() {
        assert_eq!(Profile::parse("agents"), Some(Profile::Agents));
        assert_eq!(Profile::parse("standard"), Some(Profile::Agents));
        assert_eq!(Profile::parse("codex"), Some(Profile::Agents));
        assert_eq!(Profile::parse("antigravity"), Some(Profile::Agents));
        assert_eq!(Profile::parse("gemini"), Some(Profile::Agents));
        assert_eq!(Profile::parse(" Claude "), Some(Profile::Claude));
        assert_eq!(Profile::parse("nope"), None);
    }

    #[test]
    fn aliases_store_canonical_agents() {
        let mut cfg = Config::default();
        cfg.set_profile(Profile::parse("codex").expect("codex alias"));
        assert_eq!(cfg.profile.as_deref(), Some("agents"));
        cfg.set_profile(Profile::parse("antigravity").expect("antigravity alias"));
        assert_eq!(cfg.profile.as_deref(), Some("agents"));
    }

    #[test]
    fn an_unset_or_unknown_profile_is_the_default() {
        let mut cfg = Config::default();
        assert_eq!(cfg.profile(), DEFAULT_PROFILE);
        cfg.profile = Some("nope".to_string());
        assert_eq!(cfg.profile(), DEFAULT_PROFILE);
        cfg.profile = Some("CLAUDE".to_string());
        assert_eq!(cfg.profile(), Profile::Claude);
    }

    #[test]
    fn every_profile_has_conventions() {
        for profile in Profile::ALL {
            assert!(!profile.instruction_files().is_empty());
            assert!(!profile.skill_roots().is_empty());
        }
    }
}
