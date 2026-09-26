use std::sync::{PoisonError, RwLock};

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, CapabilityKind, SlashCmd, SlashOutcome};
use config::Config;

const DEFAULT_PROFILE: Profile = Profile::Agents;
const PROFILE_SLASH: &[SlashCmd] = &[SlashCmd {
    name: "profile",
    desc: "Show or select the agent convention profile",
    aliases: &[],
    input_hint: Some("agents | claude"),
    starts_model_turn: false,
}];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Agents,
    Claude,
}

impl Profile {
    pub const ALL: [Self; 2] = [Self::Agents, Self::Claude];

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

    #[must_use]
    pub fn instruction_files(self) -> &'static [&'static str] {
        match self {
            Self::Agents => &["AGENTS.md"],
            Self::Claude => &["CLAUDE.md"],
        }
    }

    #[must_use]
    pub fn skill_roots(self) -> &'static [&'static str] {
        match self {
            Self::Agents => &[".agents/skills", ".codex/skills"],
            Self::Claude => &[".claude/skills"],
        }
    }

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

#[must_use]
pub fn profile_from_config(cfg: &Config) -> Profile {
    cfg.profile
        .as_deref()
        .and_then(Profile::parse)
        .unwrap_or(DEFAULT_PROFILE)
}

pub fn set_config_profile(cfg: &mut Config, profile: Profile) {
    cfg.profile = Some(profile.as_str().to_string());
}

#[must_use]
pub fn format_status(profile: Profile) -> String {
    let instructions = profile.instruction_files().join(", ");
    let skills = profile.skill_roots().join(", ");
    format!(
        "Profile: {}\n\n{}\n\nInstruction files: {instructions}\nSkill roots: {skills}",
        profile.as_str(),
        profile.description()
    )
}

#[must_use]
pub fn format_profiles(current: Profile) -> String {
    let mut lines = vec!["Profiles:".to_string()];
    for profile in Profile::ALL {
        let marker = if profile == current { "*" } else { " " };
        lines.push(format!(
            "{marker} {:<12} {}",
            profile.as_str(),
            profile.description()
        ));
    }
    lines.join("\n")
}

#[derive(Clone)]
pub struct ProfileCapability {
    profile: std::sync::Arc<RwLock<Profile>>,
}

impl Default for ProfileCapability {
    fn default() -> Self {
        Self {
            profile: std::sync::Arc::new(RwLock::new(DEFAULT_PROFILE)),
        }
    }
}

impl ProfileCapability {
    fn current(&self) -> Profile {
        *self.profile.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, profile: Profile) {
        *self.profile.write().unwrap_or_else(PoisonError::into_inner) = profile;
    }
}

#[async_trait]
impl Capability for ProfileCapability {
    fn name(&self) -> &'static str {
        "profile"
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Mandatory
    }

    fn description(&self) -> &'static str {
        "Agent convention profile."
    }

    fn configure(&self, cfg: &Config) {
        self.set(profile_from_config(cfg));
    }

    fn slash_commands(&self) -> &[SlashCmd] {
        PROFILE_SLASH
    }

    async fn handle_slash(&self, _verb: &str, arg: &str, _ctx: &CapabilityContext) -> SlashOutcome {
        let arg = arg.trim();
        if arg.is_empty() {
            return SlashOutcome::SysMsg(format_profiles(self.current()));
        }
        match Profile::parse(arg) {
            Some(profile) => {
                self.set(profile);
                SlashOutcome::SysMsg(format!(
                    "{}\n\nThis change is active for this process. Use the TUI profile panel or ACP Profile setting to persist it.",
                    format_status(profile)
                ))
            }
            None => SlashOutcome::SysMsg(format!(
                "Unknown profile '{arg}'.\n\n{}",
                format_profiles(self.current())
            )),
        }
    }
}

pub fn register() -> std::sync::Arc<dyn Capability> {
    std::sync::Arc::new(ProfileCapability::default())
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
        assert_eq!(Profile::parse("claude"), Some(Profile::Claude));
        assert_eq!(Profile::parse("nope"), None);
    }

    #[test]
    fn aliases_store_canonical_agents() {
        let mut cfg = Config::default();
        set_config_profile(&mut cfg, Profile::parse("codex").expect("codex alias"));
        assert_eq!(cfg.profile.as_deref(), Some("agents"));
        set_config_profile(
            &mut cfg,
            Profile::parse("antigravity").expect("antigravity alias"),
        );
        assert_eq!(cfg.profile.as_deref(), Some("agents"));
    }

    #[test]
    fn every_profile_has_conventions() {
        for profile in Profile::ALL {
            assert!(!profile.instruction_files().is_empty());
            assert!(!profile.skill_roots().is_empty());
        }
    }
}
