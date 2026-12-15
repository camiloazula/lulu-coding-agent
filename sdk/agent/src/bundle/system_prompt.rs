use capabilities_core::{Instruction, WorkflowStep};
use config::Config;

/// The agent's one-line definition (its persona).
pub const SYSTEM_PROMPT: &str = include_str!("prompts/SYSTEM_PROMPT.md");
/// The agent's instruction list (how it should operate).
pub const SYSTEM_INSTRUCTIONS: &str = include_str!("prompts/SYSTEM_INSTRUCTIONS.md");

/// The single agent's system prompt without any capability: its one-line
/// definition ([`SYSTEM_PROMPT`]) followed by its instructions
/// ([`SYSTEM_INSTRUCTIONS`]): the workflow, then the rules. See
/// [`compose_system_prompt`] for the prompt a loaded agent sends.
pub fn effective_system_prompt(cfg: &Config) -> String {
    compose_system_prompt(cfg, &[])
}

/// The system prompt of an agent whose loaded capabilities contribute
/// `instructions`: the definition, then the instructions with each
/// capability's text placed in its workflow step (`{{inspect}}`, `{{modify}}`,
/// `{{test}}`, `{{report}}` mark the places), in the order given.
///
/// Both layers are overridable from config: `cfg.system_prompt` replaces the
/// definition and `cfg.instructions` replaces the instructions. The loader sets
/// them from the user's own config file only: a project's `instructions` are
/// `cfg.project_instructions` and a project's `system_prompt` is dropped, so a
/// repository cannot replace the built-in text. Project convention files such
/// as `AGENTS.md`, and `cfg.project_instructions`, are handled by the
/// workspace-context capability instead of replacing the agent's own system
/// prompt. An override that leaves out a step's marker loses that step's place,
/// so the capability text for it follows the instructions under
/// `# Capabilities`, and no capability's guidance is dropped.
pub fn compose_system_prompt(cfg: &Config, instructions: &[Instruction]) -> String {
    let definition = cfg.system_prompt.as_deref().unwrap_or(SYSTEM_PROMPT).trim();
    let template = cfg
        .instructions
        .as_deref()
        .unwrap_or(SYSTEM_INSTRUCTIONS)
        .trim();

    let mut body = template.to_string();
    let mut unplaced: Vec<&str> = Vec::new();
    for step in WorkflowStep::ALL {
        let mut in_step: Vec<&Instruction> = instructions
            .iter()
            .filter(|i| i.step == step && !i.text.trim().is_empty())
            .collect();
        // Stable: the capability's own claim first, then registration order.
        in_step.sort_by_key(|i| i.position);
        let texts: Vec<&str> = in_step.iter().map(|i| i.text.trim()).collect();
        if body.contains(step.marker()) {
            // One bullet per instruction, under the step's own line.
            let mut bullets = String::new();
            for text in texts {
                bullets.push_str("\n   - ");
                bullets.push_str(text);
            }
            body = body.replace(step.marker(), &bullets);
        } else {
            unplaced.extend(texts);
        }
    }
    // A marker no capability filled still goes: it is not text for the model.
    for step in WorkflowStep::ALL {
        body = body.replace(step.marker(), "");
    }
    if !unplaced.is_empty() {
        body.push_str("\n\n# Capabilities\n\n");
        for text in unplaced {
            body.push_str("- ");
            body.push_str(text);
            body.push('\n');
        }
    }

    let body = body.trim();
    if body.is_empty() {
        definition.to_string()
    } else {
        format!("{definition}\n\n{body}")
    }
}

#[cfg(test)]
mod tests;
