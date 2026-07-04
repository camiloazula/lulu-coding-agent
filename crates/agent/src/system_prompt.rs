use config::Config;

/// The agent's one-line definition (its persona).
pub const SYSTEM_PROMPT: &str = include_str!("prompts/SYSTEM_PROMPT.md");
/// The agent's instruction list (how it should operate).
pub const SYSTEM_INSTRUCTIONS: &str = include_str!("prompts/SYSTEM_INSTRUCTIONS.md");

/// The single agent's base system prompt: its one-line definition
/// ([`SYSTEM_PROMPT`]) followed by its instruction list ([`SYSTEM_INSTRUCTIONS`]).
///
/// Both layers are overridable from config: `cfg.system_prompt` replaces the
/// definition and `cfg.instructions` replaces the instructions (the config
/// loader fills `cfg.instructions` from a project/global `SYSTEM_INSTRUCTIONS.md`
/// or `LULU.md`, so a user can extend the agent's instructions without editing
/// code). Each loaded capability's own instruction block is composed on top of
/// this in [`crate::bundle::build_agent`], so the agent receives all tools and
/// all capability features.
pub fn effective_system_prompt(cfg: &Config) -> String {
    let definition = cfg.system_prompt.as_deref().unwrap_or(SYSTEM_PROMPT).trim();
    let instructions = cfg
        .instructions
        .as_deref()
        .unwrap_or(SYSTEM_INSTRUCTIONS)
        .trim();
    if instructions.is_empty() {
        definition.to_string()
    } else {
        format!("{definition}\n\n{instructions}")
    }
}
