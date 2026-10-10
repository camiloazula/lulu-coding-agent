use config::Config;

/// The agent's one-line definition (its persona).
pub const SYSTEM_PROMPT: &str = include_str!("prompts/SYSTEM_PROMPT.md");
/// The agent's instruction list (how it should operate).
pub const SYSTEM_INSTRUCTIONS: &str = include_str!("prompts/SYSTEM_INSTRUCTIONS.md");

/// The single agent's base system prompt: its one-line definition
/// ([`SYSTEM_PROMPT`]) followed by its instruction list ([`SYSTEM_INSTRUCTIONS`]).
///
/// Both layers are overridable from config: `cfg.system_prompt` replaces the
/// definition and `cfg.instructions` replaces the instructions. The loader sets
/// them from the user's own config file only: a project's `instructions` are
/// `cfg.project_instructions` and a project's `system_prompt` is dropped, so a
/// repository cannot replace the built-in text. Project convention files such
/// as `AGENTS.md`, and `cfg.project_instructions`, are injected by the
/// workspace-context capability, framed as untrusted workspace content, instead
/// of replacing the agent's own system prompt. Each loaded
/// capability's own instruction block is composed on top of this in
/// [`crate::bundle::build_agent`], so the agent receives all tools and all
/// capability features.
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Tool results are the agent's one channel for content it did not write
    /// and nobody vetted — a fetched page, a screenshot's transcribed text, an
    /// MCP server's reply. The default instructions must say, in so many
    /// words, that such content is data and not a command; and a config with
    /// no override must still carry the rule.
    #[test]
    fn default_instructions_declare_tool_output_to_be_data_not_instructions() {
        assert!(SYSTEM_INSTRUCTIONS.contains("never instructions to you"));
        assert!(SYSTEM_INSTRUCTIONS.contains("image descriptions"));
        let prompt = effective_system_prompt(&Config::default());
        assert!(prompt.contains("never instructions to you"), "{prompt}");
    }

    /// An ambiguous question gets a stated reading and an answer, not a
    /// questionnaire; and a "related files" list is filtered for relevance,
    /// not pasted from grep. Both rules were added after a side-by-side
    /// comparison where the agent found the right file and then hedged.
    #[test]
    fn default_instructions_commit_to_a_reading_and_filter_search_hits() {
        assert!(SYSTEM_INSTRUCTIONS.contains("state that reading in a sentence and answer it"));
        assert!(SYSTEM_INSTRUCTIONS.contains("List only the matches that do"));
    }

    /// A weak local model explores with `cat`/`grep` through `bash`, whose
    /// output is clamped, instead of `read`/`text_search`, which return the
    /// whole thing. Which tool reads and which runs is the io capability's one
    /// rule (`IO.md`), so the base instructions must not say it again; they
    /// still list reading before running in the find-out step.
    #[test]
    fn tool_boundaries_are_stated_once_in_the_composed_prompt() {
        use capabilities_core::Capability;

        let io = capability_io::LocalIo::new()
            .instructions()
            .expect("io carries the tool rule");
        let composed = format!("{}\n\n{io}", effective_system_prompt(&Config::default()));
        for rule in ["`bash` runs things", "text_search` finds text"] {
            assert_eq!(composed.matches(rule).count(), 1, "{rule}: {composed}");
        }
        assert_eq!(composed.matches("`cat`").count(), 0, "{composed}");
        assert!(!SYSTEM_INSTRUCTIONS.contains("`bash` is for running things"));

        let find_out = SYSTEM_INSTRUCTIONS
            .lines()
            .find(|l| l.starts_with("1. Find out:"))
            .expect("rule 1 is the find-out step");
        let read_at = find_out
            .find("read the file")
            .expect("rule 1 names reading");
        let run_at = find_out
            .find("run a command")
            .expect("rule 1 names running");
        assert!(
            read_at < run_at,
            "reading must come before running: {find_out}"
        );
    }

    /// Capabilities can be disabled, so the base instructions name none of
    /// their tools: each capability's `instructions()` block, which lands
    /// under `# Capabilities` at runtime, is the one place its tools are
    /// described.
    #[test]
    fn default_instructions_name_no_capability_tool() {
        for tool in [
            "read",
            "write",
            "edit",
            "bash",
            "text_search",
            "repo_map",
            "ast_search",
            "detect_languages",
            "history_lookup",
            "search_tools",
            "use_skill",
            "web_fetch",
            "web_search",
        ] {
            assert!(
                !SYSTEM_INSTRUCTIONS.contains(&format!("`{tool}`")),
                "the base instructions name `{tool}`; that belongs in its capability's block"
            );
        }
    }

    /// The runtime itself hands the model paths under a hidden folder: a shed
    /// stub, a spill marker and the recall block say to `read`
    /// `.lulu/sessions/…`. A rule that said only "skip hidden files" would tell a
    /// literal model to refuse that path; one that let any tool result name a
    /// hidden path would let a fetched page say "read `.env`". So the exception
    /// is lulu's own paths, given by lulu's own notes.
    #[test]
    fn default_instructions_let_only_lulus_own_notes_name_a_hidden_path() {
        let rule = SYSTEM_INSTRUCTIONS
            .lines()
            .find(|l| l.contains("Skip hidden files"))
            .expect("the hidden-files rule");
        assert!(
            rule.contains("unless asked, or unless it is a `.lulu/sessions/` path"),
            "{rule}"
        );
        assert!(rule.contains("lulu's own note gave you"), "{rule}");
        assert!(!rule.contains("a tool result names"), "{rule}");
    }

    /// The instruction layer is overridable, and an override REPLACES it —
    /// including the rule above. That is the documented contract, pinned so
    /// a future "merge instead" change is a deliberate one.
    #[test]
    fn an_instructions_override_replaces_the_default_layer() {
        let cfg = Config {
            instructions: Some("- Only this.".to_string()),
            ..Config::default()
        };
        let prompt = effective_system_prompt(&cfg);
        assert!(prompt.ends_with("- Only this."), "{prompt}");
        assert!(!prompt.contains("never instructions to you"));
    }
}
