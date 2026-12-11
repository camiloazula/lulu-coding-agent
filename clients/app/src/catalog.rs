//! What the registered capabilities add to what the window lists: the
//! skills the palette offers beside the commands, and the tools Help's
//! "What each tool does" section describes. Read from the started agent
//! once (`Catalog::of`) and kept as a global the palette and Help read.

use agent::capabilities_core::SlashCommandSpec;
use agent::commands::Builtin;
use agent::model::ToolDef;
use agent::AgentBundle;
use gpui_kit::Global;

/// A skill, as the palette lists it: a slash command a capability adds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRow {
    pub name: String,
    pub description: String,
    pub aliases: Vec<String>,
    /// What it takes after its name.
    pub usage: Option<String>,
}

/// A tool, as Help describes it: the label a step row starts with and the
/// description the model reads, both from the tool's own metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRow {
    pub name: String,
    pub label: String,
    pub description: String,
}

/// The skills and tools of the started agent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    pub skills: Vec<SkillRow>,
    pub tools: Vec<ToolRow>,
}

impl Global for Catalog {}

impl Catalog {
    /// What `bundle`'s capabilities contribute, for a session with no
    /// profile applied (the configured defaults).
    #[must_use]
    pub fn of(bundle: &AgentBundle) -> Self {
        Self::new(bundle.slash_commands(""), bundle.runner.tool_defs())
    }

    /// The skills among `commands` (the ones that are not builtins, and not
    /// the terminal's alone) and the tools `defs` describe, by name.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn new(commands: Vec<SlashCommandSpec>, defs: Vec<ToolDef>) -> Self {
        let skills = commands
            .into_iter()
            .filter(|command| command.scope.in_app() && Builtin::for_verb(&command.name).is_none())
            .map(|command| SkillRow {
                name: command.name,
                description: command.description,
                aliases: command.aliases,
                usage: command.input_hint,
            })
            .collect();
        let mut tools: Vec<ToolRow> = defs
            .into_iter()
            .map(|def| ToolRow {
                label: def.label(&serde_json::Value::Null).verb,
                name: def.name,
                description: def.description,
            })
            .collect();
        tools.sort_by(|a, b| a.name.cmp(&b.name));
        Self { skills, tools }
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    #[test]
    fn skills_are_the_commands_that_are_not_builtins_and_tools_read_their_labels() {
        let commands = vec![
            SlashCommandSpec::new("model", "builtin"),
            SlashCommandSpec::new("help", "an alias of a builtin"),
            SlashCommandSpec::new("release-model", "Take a project to a public release"),
            SlashCommandSpec::new("only-terminal", "x").tui_only(),
        ];
        let defs = vec![
            ToolDef::new("search_files", "Find files", serde_json::json!({})),
            ToolDef::new("read", "Read a file", serde_json::json!({})),
        ];
        let catalog = Catalog::new(commands, defs);
        assert_eq!(
            catalog
                .skills
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            ["release-model"]
        );
        assert_eq!(
            catalog
                .tools
                .iter()
                .map(|t| (t.name.as_str(), t.label.as_str()))
                .collect::<Vec<_>>(),
            [("read", "Read"), ("search_files", "Search files")]
        );
    }
}
