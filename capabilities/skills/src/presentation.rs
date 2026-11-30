use capabilities_core::{CapabilityContext, SlashCmd, SlashCommandSpec, SlashOutcome};
use std::fmt::Write as _;

use crate::capability::SkillsCapability;
use crate::skill::Skill;
use crate::trust::{off_words, SkillTrustState};
use crate::use_skill::first_chars;

pub(crate) const SKILLS_SLASH: [SlashCmd; 1] = [SlashCmd {
    name: "skills",
    desc: "List or reload Agent Skills",
    aliases: &[],
    input_hint: Some(
        "text | new | remove | trust | untrust | on | off <name> | folder add | remove | on | off <path>",
    ),
    starts_model_turn: false,
}];

/// One chat command per skill of the session in `ctx`.
pub(crate) fn dynamic_slash_commands(
    capability: &SkillsCapability,
    ctx: &CapabilityContext,
) -> Vec<SlashCommandSpec> {
    capability
        .skills(ctx)
        .into_iter()
        .filter(|skill| capability.is_on(skill))
        .map(|skill| {
            SlashCommandSpec::new(skill.name, skill.description)
                .input_hint("optional instructions")
                .model_turn()
        })
        .collect()
}

/// The Skills index for the session in `ctx`: its profile's visible skills,
/// or `None` when there are none. Sent at the end of that session's system
/// prompt on every request, so a profile change reaches the next one.
pub(crate) fn index(capability: &SkillsCapability, ctx: &CapabilityContext) -> Option<String> {
    let skills = capability.skills(ctx);
    let visible: Vec<&Skill> = skills
        .iter()
        .filter(|skill| capability.is_on(skill) && capability.is_visible(skill))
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

/// What `/skills` says where it is not a client's own command (a one-shot
/// run): the forms that change a skill need a client to write the config.
const ELSEWHERE: &str = "Usage: /skills [list | reload]. To turn a skill on or off, trust, \
     add or remove one, use /skills in lulu's terminal, app or editor session.";

pub(crate) fn handle_slash(
    capability: &SkillsCapability,
    verb: &str,
    arg: &str,
    ctx: &CapabilityContext,
) -> SlashOutcome {
    if verb != "skills" {
        return match capability.lookup_skill(ctx, verb) {
            Some(skill) if !capability.is_on(&skill) => SlashOutcome::SysMsg(off_words(verb)),
            Some(_) => SlashOutcome::Chat(skill_invocation_prompt(verb, arg)),
            None => SlashOutcome::Unhandled,
        };
    }
    match parse_skills_subcommand(arg) {
        SkillsSubcommand::List => SlashOutcome::SysMsg(capability.list_message(ctx)),
        SkillsSubcommand::Reload => SlashOutcome::SysMsg(capability.reload_message(ctx)),
        SkillsSubcommand::Trust | SkillsSubcommand::Untrust | SkillsSubcommand::Unknown => {
            SlashOutcome::SysMsg(ELSEWHERE.to_string())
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
        let skills = self.skills(ctx);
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
