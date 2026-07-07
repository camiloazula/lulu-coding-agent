//! Agent Skills capability.

mod discovery;
mod skill;
mod trust;
mod use_skill;

use std::collections::HashMap;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::sync::{PoisonError, RwLock};

use async_trait::async_trait;
use capabilities_core::{
    workspace_fs, Capability, CapabilityContext, CapabilityKind, SlashCmd, SlashOutcome,
    ToolResponse,
};
use model::{ApprovalDecision, Tool};
use serde_json::Value;
use tool_macro::tool;

pub use skill::{Skill, SkillRoot, MAX_SKILL_BODY_BYTES};
pub use trust::{skill_trust_key, trust_key, trust_state_from_config, SkillTrustState};

use trust::{session_grant_key, session_grants};
use use_skill::{first_chars, read_utf8_capped, UseSkillArgs, UseSkillData};

pub use discovery::MAX_SKILLS;

const DEFAULT_TRUST_PROJECT_SKILLS: TrustMode = TrustMode::Prompt;
const SKILLS_SLASH: [SlashCmd; 1] = [SlashCmd {
    name: "skills",
    desc: "Open the skills panel",
}];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrustMode {
    Prompt,
    Never,
}

impl TrustMode {
    const ALL: [Self; 2] = [Self::Prompt, Self::Never];

    fn as_str(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Never => "never",
        }
    }

    fn from_config(value: Option<&str>) -> Self {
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

#[derive(Default)]
pub struct SkillsCapability {
    skills: RwLock<Vec<Skill>>,
    trust_mode: RwLock<TrustMode>,
    trusted_pins: RwLock<HashMap<String, String>>,
}

impl Clone for SkillsCapability {
    fn clone(&self) -> Self {
        let skills = self
            .skills
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let trust_mode = *self
            .trust_mode
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let trusted_pins = self
            .trusted_pins
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        Self {
            skills: RwLock::new(skills),
            trust_mode: RwLock::new(trust_mode),
            trusted_pins: RwLock::new(trusted_pins),
        }
    }
}

#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(SkillsCapability::default())
}

#[async_trait]
impl Capability for SkillsCapability {
    fn name(&self) -> &'static str {
        "skills"
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Open
    }

    fn description(&self) -> &'static str {
        "Agent skill loader."
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        vec![self.use_skill_tool()]
    }

    fn slash_commands(&self) -> &[SlashCmd] {
        &SKILLS_SLASH
    }

    fn configure(&self, cfg: &config::Config) {
        let skills = discovery::discover(&discovery::default_roots());
        *self.skills.write().unwrap_or_else(PoisonError::into_inner) = skills;
        *self
            .trust_mode
            .write()
            .unwrap_or_else(PoisonError::into_inner) =
            TrustMode::from_config(cfg.skills_trust_mode().as_deref());
        *self
            .trusted_pins
            .write()
            .unwrap_or_else(PoisonError::into_inner) = cfg.skills_trusted_pins();
    }

    fn instructions(&self) -> Option<String> {
        let skills = self.skills.read().unwrap_or_else(PoisonError::into_inner);
        let visible: Vec<&Skill> = skills
            .iter()
            .filter(|skill| self.is_visible(skill))
            .collect();
        if visible.is_empty() {
            return None;
        }

        let mut out = String::from(
            "## Skills\n\
             Reusable procedural guides. When a task matches a description below, call\n\
             `use_skill` with the skill's name BEFORE improvising the procedure yourself.\n",
        );
        for skill in visible {
            out.push_str("- ");
            out.push_str(&skill.name);
            out.push_str(": ");
            out.push_str(&skill.description);
            out.push('\n');
        }
        Some(out)
    }

    fn default_config(&self) -> serde_json::Map<String, Value> {
        let mut m = serde_json::Map::new();
        m.insert(
            "trust_project_skills".to_string(),
            Value::String(DEFAULT_TRUST_PROJECT_SKILLS.as_str().to_string()),
        );
        m
    }

    async fn handle_slash(&self, verb: &str, arg: &str, ctx: &CapabilityContext) -> SlashOutcome {
        if verb != "skills" {
            return SlashOutcome::Unhandled;
        }
        match parse_skills_subcommand(arg) {
            SkillsSubcommand::List => SlashOutcome::SysMsg(self.list_message(ctx)),
            SkillsSubcommand::Reload => SlashOutcome::SysMsg(self.reload_message()),
            SkillsSubcommand::Trust | SkillsSubcommand::Untrust => SlashOutcome::SysMsg(
                "Open /skills in the CLI and select a project skill to update durable trust pins."
                    .to_string(),
            ),
            SkillsSubcommand::Unknown => SlashOutcome::SysMsg("Usage: /skills".to_string()),
        }
    }
}

impl SkillsCapability {
    fn is_visible(&self, skill: &Skill) -> bool {
        skill.root == SkillRoot::Global || self.is_durably_trusted(skill)
    }

    fn is_durably_trusted(&self, skill: &Skill) -> bool {
        let Some(key) = skill_trust_key(skill) else {
            return false;
        };
        self.trusted_pins
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .is_some_and(|hash| hash == &skill.content_hash)
    }

    fn lookup_skill(&self, name: &str) -> Option<Skill> {
        self.skills
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|skill| skill.name == name)
            .cloned()
    }

    fn skill_names(&self) -> Vec<String> {
        self.skills
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|skill| skill.name.clone())
            .collect()
    }

    fn list_message(&self, ctx: &CapabilityContext) -> String {
        let skills = self
            .skills
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        format_skills_list(&skills, |skill| self.trust_state(ctx, skill))
    }

    fn reload_message(&self) -> String {
        let before: HashSet<String> = self.skill_names().into_iter().collect();
        let after_skills = discovery::discover(&discovery::default_roots());
        let after: HashSet<String> = after_skills
            .iter()
            .map(|skill| skill.name.clone())
            .collect();
        *self.skills.write().unwrap_or_else(PoisonError::into_inner) = after_skills;
        let added = after.difference(&before).count();
        let removed = before.difference(&after).count();
        format!(
            "Reloaded skills: {added} added, {removed} removed. The system-prompt Skills index updates fully on the next config refresh or session rebuild."
        )
    }

    fn trust_state(&self, ctx: &CapabilityContext, skill: &Skill) -> SkillTrustState {
        if skill.root == SkillRoot::Global || self.is_durably_trusted(skill) {
            return SkillTrustState::Trusted;
        }
        let Some(key) = session_grant_key(skill) else {
            return SkillTrustState::Untrusted;
        };
        if session_grants(ctx)
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&key)
        {
            SkillTrustState::Session
        } else {
            SkillTrustState::Untrusted
        }
    }

    fn trust_mode(&self) -> TrustMode {
        *self
            .trust_mode
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

    async fn ensure_skill_trusted(
        &self,
        ctx: &CapabilityContext,
        skill: &Skill,
    ) -> Result<(), String> {
        if skill.root == SkillRoot::Global || self.is_durably_trusted(skill) {
            return Ok(());
        }
        let grant_key = session_grant_key(skill).unwrap_or_else(|| {
            format!(
                "{}:{}:{}",
                skill.dir.display(),
                skill.name,
                skill.content_hash
            )
        });
        if session_grants(ctx)
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&grant_key)
        {
            return Ok(());
        }

        if self.trust_mode() == TrustMode::Never {
            return Err(format!(
                "Project skill '{}' is not trusted. Open `/skills` and select it to pin this SKILL.md hash.",
                skill.name
            ));
        }

        let args = serde_json::json!({
            "skill": skill.name,
            "root": skill.root.as_str(),
            "directory": skill.dir.display().to_string(),
            "content_hash": skill.content_hash,
        });
        match ctx.approval.approve("use_skill", &args).await {
            ApprovalDecision::Allow => {
                session_grants(ctx)
                    .write()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(grant_key);
                Ok(())
            }
            ApprovalDecision::Deny(reason) => Err(reason),
        }
    }

    #[tool(
        name = "use_skill",
        description = "Load a skill — a reusable procedural guide. Pass the skill name from the Skills list; optionally pass `file` to fetch a support file the skill references.",
        read_only
    )]
    #[tracing::instrument(
        name = "tool.use_skill",
        skip_all,
        fields(skill.name = %args.name, skill.file = ?args.file)
    )]
    async fn use_skill(
        &self,
        ctx: CapabilityContext,
        args: UseSkillArgs,
    ) -> Result<ToolResponse<UseSkillData>, String> {
        let skill = self.lookup_skill(&args.name).ok_or_else(|| {
            let names = self.skill_names().join(", ");
            if names.is_empty() {
                "Unknown skill; no skills are currently loaded.".to_string()
            } else {
                format!("Unknown skill '{}'. Available skills: {names}.", args.name)
            }
        })?;
        self.ensure_skill_trusted(&ctx, &skill).await?;

        match args.file {
            None => {
                let content = format!(
                    "Skill: {}\nDirectory: {}\n\n{}",
                    skill.name,
                    skill.dir.display(),
                    skill.body
                );
                Ok(ToolResponse::ok(
                    format!("Loaded skill '{}'.", skill.name),
                    UseSkillData {
                        name: skill.name,
                        root: skill.root.as_str().to_string(),
                        path: skill.dir.display().to_string(),
                        content,
                    },
                ))
            }
            Some(file) => {
                let rel = Path::new(&file);
                let opened = workspace_fs::open_file_nofollow(&skill.dir, rel, "skills")
                    .map_err(|error| format!("Could not read skill file '{file}': {error}"))?;
                let (content, truncated) = read_utf8_capped(opened)?;
                let data = UseSkillData {
                    name: skill.name.clone(),
                    root: skill.root.as_str().to_string(),
                    path: skill.dir.join(&file).display().to_string(),
                    content,
                };
                if truncated {
                    Ok(ToolResponse::truncated(
                        format!("Loaded truncated skill support file '{file}'."),
                        data,
                    ))
                } else {
                    Ok(ToolResponse::ok(
                        format!("Loaded skill support file '{file}'."),
                        data,
                    ))
                }
            }
        }
    }

    #[cfg(test)]
    fn set_test_skills(&self, skills: Vec<Skill>) {
        *self.skills.write().unwrap_or_else(PoisonError::into_inner) = skills;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SkillsSubcommand {
    List,
    Reload,
    Trust,
    Untrust,
    Unknown,
}

fn parse_skills_subcommand(arg: &str) -> SkillsSubcommand {
    match arg.split_whitespace().next().unwrap_or("list") {
        "" | "list" => SkillsSubcommand::List,
        "reload" => SkillsSubcommand::Reload,
        "trust" => SkillsSubcommand::Trust,
        "untrust" => SkillsSubcommand::Untrust,
        _ => SkillsSubcommand::Unknown,
    }
}

#[must_use]
pub fn discover_current() -> Vec<Skill> {
    discovery::discover(&discovery::default_roots())
}

#[must_use]
pub fn format_skills_list(
    skills: &[Skill],
    trust_state: impl Fn(&Skill) -> SkillTrustState,
) -> String {
    if skills.is_empty() {
        return "No skills discovered.".to_string();
    }
    let mut out = String::from("Skills:\nname | root | trust | description\n");
    for skill in skills {
        let _ = writeln!(
            out,
            "{} | {} | {} | {}",
            skill.name,
            skill.root.as_str(),
            trust_state(skill).as_str(),
            first_chars(&skill.description, 60)
        );
    }
    out
}

#[cfg(test)]
mod tests;
