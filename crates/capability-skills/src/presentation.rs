use std::fmt::Write as _;
use std::sync::PoisonError;

use capabilities_core::{CapabilityContext, SlashCmd, SlashCommandSpec, SlashOutcome};

use crate::capability::SkillsCapability;
use crate::skill::Skill;
use crate::trust::SkillTrustState;
use crate::use_skill::first_chars;

pub(crate) const SKILLS_SLASH: [SlashCmd; 1] = [SlashCmd {
    name: "skills",
    desc: "List or reload Agent Skills",
    aliases: &[],
    input_hint: Some("list | reload"),
    starts_model_turn: false,
}];

pub(crate) fn dynamic_slash_commands(capability: &SkillsCapability) -> Vec<SlashCommandSpec> {
    capability
        .state
        .skills
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .map(|skill| {
            SlashCommandSpec::new(skill.name.clone(), skill.description.clone())
                .input_hint("optional instructions")
                .model_turn()
        })
        .collect()
}

pub(crate) fn instructions(capability: &SkillsCapability) -> Option<String> {
    let skills = capability
        .state
        .skills
        .read()
        .unwrap_or_else(PoisonError::into_inner);
    let visible: Vec<&Skill> = skills
        .iter()
        .filter(|skill| capability.is_visible(skill))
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

pub(crate) fn handle_slash(
    capability: &SkillsCapability,
    verb: &str,
    arg: &str,
    ctx: &CapabilityContext,
) -> SlashOutcome {
    if verb != "skills" {
        return if capability.lookup_skill(verb).is_some() {
            SlashOutcome::Chat(skill_invocation_prompt(verb, arg))
        } else {
            SlashOutcome::Unhandled
        };
    }
    match parse_skills_subcommand(arg) {
        SkillsSubcommand::List => SlashOutcome::SysMsg(capability.list_message(ctx)),
        SkillsSubcommand::Reload => SlashOutcome::SysMsg(capability.reload_message()),
        SkillsSubcommand::Trust | SkillsSubcommand::Untrust => SlashOutcome::SysMsg(
            "Open /skills in the CLI and select a project skill to update durable trust pins."
                .to_string(),
        ),
        SkillsSubcommand::Unknown => {
            SlashOutcome::SysMsg("Usage: /skills [list | reload]".to_string())
        }
    }
}

fn skill_invocation_prompt(skill_name: &str, arg: &str) -> String {
    let arg = arg.trim();
    if arg.is_empty() {
        format!("Use the `{skill_name}` skill.")
    } else {
        format!("Use the `{skill_name}` skill with these arguments:\n\n{arg}")
    }
}

impl SkillsCapability {
    pub(crate) fn list_message(&self, ctx: &CapabilityContext) -> String {
        let skills = self
            .state
            .skills
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        format_skills_list(&skills, |skill| self.trust_state(ctx, skill))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkillsSubcommand {
    List,
    Reload,
    Trust,
    Untrust,
    Unknown,
}

pub(crate) fn parse_skills_subcommand(arg: &str) -> SkillsSubcommand {
    match arg
        .split_whitespace()
        .next()
        .unwrap_or("list")
        .to_ascii_lowercase()
        .as_str()
    {
        "" | "list" => SkillsSubcommand::List,
        "reload" => SkillsSubcommand::Reload,
        "trust" => SkillsSubcommand::Trust,
        "untrust" => SkillsSubcommand::Untrust,
        _ => SkillsSubcommand::Unknown,
    }
}

#[must_use]
pub fn format_skills_list(
    skills: &[Skill],
    trust_state: impl Fn(&Skill) -> SkillTrustState,
) -> String {
    if skills.is_empty() {
        return "No skills discovered.".to_string();
    }
    let mut out =
        String::from("| Name | Root | Trust | Description |\n| --- | --- | --- | --- |\n");
    for skill in skills {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} |",
            skill.name.replace('|', "\\|"),
            skill.root.as_str(),
            trust_state(skill).as_str(),
            first_chars(&skill.description, 60).replace('|', "\\|")
        );
    }
    out
}
