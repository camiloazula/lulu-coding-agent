//! What the Skills sheet (`/skills`) lists and does, for every frontend that
//! draws one: the Agent Skills the session's profile finds, by folder, each
//! with its trust and the words that say it. A project skill is a toggle, its
//! trust: asking pins it trusted in the config, or removes the pin. A global
//! skill is always trusted, so it cannot be changed. The last row reloads the
//! folders. A client draws the rows and carries out the [`TrustChange`].

use std::path::PathBuf;

use config::{Config, Profile};

use crate::trust::{skill_trust_key, trust_state_from_config, SkillTrustState};
use crate::{discover_for_profile, Skill, SkillRoot, SkillsConfigExt as _};

/// The reload row's id; a skill's is [`Entry::id`].
pub const RELOAD_ID: &str = "reload";
/// The reload row's label.
pub const RELOAD_LABEL: &str = "Reload";
/// What the reload row says it does.
pub const RELOAD_DESCRIPTION: &str = "Look for skills again";
/// The heading the reload row sits under.
pub const FOLDERS_GROUP: &str = "Folders";
/// The line under the sheet.
pub const NOTE: &str =
    "Project skills ask before they load until you trust them; global skills are always trusted.";
/// What a client says once the folders were read again.
pub const REFRESHED: &str = "Skills refreshed.";

/// One skill the sheet lists.
#[derive(Debug, Clone)]
pub struct Entry {
    pub skill: Skill,
    pub trust: SkillTrustState,
}

impl Entry {
    /// The row's id: its folder and its name, since a project skill and a
    /// global one may share a name.
    #[must_use]
    pub fn id(&self) -> String {
        format!("{}:{}", self.skill.root.as_str(), self.skill.name)
    }

    /// The group heading it sits under.
    #[must_use]
    pub const fn group(&self) -> &'static str {
        match self.skill.root {
            SkillRoot::Project => "Project",
            SkillRoot::Global => "Global",
        }
    }

    /// Whether its trust is a choice: a global skill is always trusted.
    #[must_use]
    pub fn can_change(&self) -> bool {
        self.skill.root == SkillRoot::Project
    }

    /// Whether the config pins it trusted. A grant for this session only is
    /// not a pin, so it reads `off` and says so in [`Self::detail`].
    #[must_use]
    pub fn pinned(&self) -> bool {
        self.trust == SkillTrustState::Trusted
    }

    /// What its trust means, for a project skill.
    #[must_use]
    pub const fn detail(&self) -> Option<&'static str> {
        if !matches!(self.skill.root, SkillRoot::Project) {
            return None;
        }
        Some(match self.trust {
            SkillTrustState::Trusted => "Trusted: loads without asking",
            SkillTrustState::Session => "Trusted for this session only; enter trusts it for good",
            SkillTrustState::Untrusted => "Untrusted: asks before it loads",
        })
    }

    /// The change that flips its trust, `None` for a global skill (always
    /// trusted) or a project skill with no workspace to key a pin by.
    #[must_use]
    pub fn toggle(&self) -> Option<TrustChange> {
        if !self.can_change() {
            return None;
        }
        let key = skill_trust_key(&self.skill)?;
        Some(if self.pinned() {
            TrustChange::Unpin { key }
        } else {
            TrustChange::Pin {
                key,
                hash: self.skill.content_hash.clone(),
            }
        })
    }
}

/// A change to a skill's trust in the config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustChange {
    /// Trust the skill whose content has this hash, for good.
    Pin { key: String, hash: String },
    /// Take the pin away: the skill asks before it loads again.
    Unpin { key: String },
}

impl TrustChange {
    /// Write the change into `cfg`.
    pub fn apply(&self, cfg: &mut Config) {
        match self {
            Self::Pin { key, hash } => cfg.set_skill_trust_pin(key.clone(), hash.clone()),
            Self::Unpin { key } => cfg.remove_skill_trust_pin(key),
        }
    }
}

/// The skills `profile` finds in the session's folders, project skills first,
/// then global ones, each with its trust under `cfg`.
#[must_use]
pub fn entries(cfg: &Config, profile: Profile, workspace_dirs: &[PathBuf]) -> Vec<Entry> {
    let mut found: Vec<Entry> = discover_for_profile(profile, workspace_dirs)
        .into_iter()
        .map(|skill| {
            let trust = trust_state_from_config(&skill, cfg);
            Entry { skill, trust }
        })
        .collect();
    // Project skills first (`SkillRoot` orders Global before Project).
    found.sort_by_key(|entry| std::cmp::Reverse(entry.skill.root));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_project_skill(workspace: &std::path::Path, name: &str) {
        let dir = workspace.join(".agents/skills").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: Test skill\n---\nBody\n"),
        )
        .unwrap();
    }

    #[test]
    fn a_project_skill_starts_untrusted_and_a_toggle_pins_then_unpins_it() {
        let workspace = tempfile::tempdir().unwrap();
        write_project_skill(workspace.path(), "project");
        let dirs = [workspace.path().to_path_buf()];
        let mut cfg = Config::default();

        let found = entries(&cfg, config::DEFAULT_PROFILE, &dirs);
        let entry = found
            .iter()
            .find(|entry| entry.skill.name == "project")
            .unwrap();
        assert_eq!(entry.group(), "Project");
        assert_eq!(entry.detail(), Some("Untrusted: asks before it loads"));
        assert!(!entry.pinned());
        entry.toggle().unwrap().apply(&mut cfg);
        assert!(cfg
            .skills_trusted_pins()
            .keys()
            .any(|key| key.ends_with(":project")));

        let found = entries(&cfg, config::DEFAULT_PROFILE, &dirs);
        let entry = found
            .iter()
            .find(|entry| entry.skill.name == "project")
            .unwrap();
        assert_eq!(entry.detail(), Some("Trusted: loads without asking"));
        entry.toggle().unwrap().apply(&mut cfg);
        assert!(cfg.skills_trusted_pins().is_empty());
    }

    #[test]
    fn a_global_skill_is_always_trusted_and_has_nothing_to_toggle() {
        let entry = Entry {
            skill: Skill {
                name: "global".to_string(),
                description: "d".to_string(),
                body: String::new(),
                body_truncated: false,
                dir: PathBuf::from("/home/you/.agents/skills/global"),
                root: SkillRoot::Global,
                content_hash: "h".to_string(),
            },
            trust: SkillTrustState::Trusted,
        };
        assert_eq!(entry.group(), "Global");
        assert_eq!(entry.id(), "global:global");
        assert!(!entry.can_change());
        assert_eq!(entry.detail(), None);
        assert_eq!(entry.toggle(), None);
    }

    #[test]
    fn project_skills_come_before_global_ones() {
        let workspace = tempfile::tempdir().unwrap();
        write_project_skill(workspace.path(), "one");
        let found = entries(
            &Config::default(),
            config::DEFAULT_PROFILE,
            &[workspace.path().to_path_buf()],
        );
        let roots: Vec<_> = found.iter().map(|entry| entry.skill.root).collect();
        let mut sorted = roots.clone();
        sorted.sort_by_key(|root| std::cmp::Reverse(*root));
        assert_eq!(roots, sorted);
    }
}
